//! The edits of automation lanes, what a lane's target is, and how lanes follow an
//! instrument that changes.

use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

use cubed_dsp::catalog::{automation, effect_spec, node_spec, Automation, ParamKind, ParamSpec};
use cubed_dsp::patch_edit::PatchDoc;
use serde_json::{json, Value};

use super::fields::{self, number_of, point_to_add, point_to_set, PointSet};
use super::history::Change;
use super::{Changes, NativeDoc};
use crate::edit::json::Res;
use crate::native::clip::{brief, MAX_LANES, MAX_LANE_POINTS, MAX_PARAM_TARGETS, MAX_SONG_POINTS};
use crate::native::{
    parse_instrument, Lane, Lanes, Point, Target, MAX_PATTERN_ROWS, TICKS_PER_ROW,
};

/// What an edit of a lane asks for.
#[derive(Clone, Debug, PartialEq)]
pub struct LaneEdit {
    pub target: Target,
    pub add: Vec<PointSet>,
    pub set: Vec<PointSet>,
    pub remove: Vec<u32>,
    /// The old points from the first tick up to the second (without it) go first.
    pub replace: Option<(u32, u32)>,
    pub off: Option<bool>,
}

impl LaneEdit {
    pub fn new(target: Target) -> LaneEdit {
        LaneEdit {
            target,
            add: Vec::new(),
            set: Vec::new(),
            remove: Vec::new(),
            replace: None,
            off: None,
        }
    }
}

/// What an edit of a lane did.
#[derive(Clone, Debug, PartialEq)]
pub struct LaneEdited {
    /// The ids of the points added, in their order (0: another point of the edit took its
    /// place).
    pub ids: Vec<u32>,
    /// Points in the lane now; 0 is no lane.
    pub count: usize,
    /// The `rev` of the track's lanes now.
    pub rev: u64,
}

/// What happened to the lanes of an instrument that became another one.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Remap {
    /// Lanes that move the same parameter of the new one: (from, to).
    pub moved: Vec<(String, String)>,
    /// Lanes that found none, with the reason; they stay as they were.
    pub left: Vec<(String, String)>,
}

impl Remap {
    fn note_moved(&mut self, from: &Target, to: &Target) {
        let row = (from.to_string(), to.to_string());
        if !self.moved.contains(&row) {
            self.moved.push(row);
        }
    }

    fn note_left(&mut self, from: &Target, why: String) {
        let row = (from.to_string(), why);
        if !self.left.contains(&row) {
            self.left.push(row);
        }
    }

    pub fn is_empty(&self) -> bool {
        self.moved.is_empty() && self.left.is_empty()
    }

    /// Puts `lanes = {moved = [{from, to}], left = [{target, reason}]}` into a result, if
    /// there is something to say.
    pub(super) fn add_to(&self, result: &mut Value) {
        if self.is_empty() {
            return;
        }
        let row = |a: &str, b: &str, (x, y): &(String, String)| json!({a: x, b: y});
        result["lanes"] = json!({
            "moved": self.moved.iter().map(|r| row("from", "to", r)).collect::<Vec<_>>(),
            "left": self.left.iter().map(|r| row("target", "reason", r)).collect::<Vec<_>>(),
        });
    }
}

/// A node of a patch as a lane sees it.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Part {
    pub id: String,
    pub type_name: String,
    /// What it is called: its own name, else its type's, with a number where the patch has
    /// several.
    pub label: String,
    /// Its own name, if it has one.
    name: String,
    /// Which of its type it is, from 0.
    nth: usize,
}

/// The nodes and effects of a patch that have parameters, voice nodes first, then the
/// effects in the order they work in.
pub(super) fn parts(doc: &PatchDoc) -> Vec<Part> {
    let effects = doc.effects();
    let mut list: Vec<_> = doc
        .nodes()
        .into_iter()
        .filter(|n| effect_spec(&n.type_name).is_none())
        .collect();
    list.extend(effects);
    let mut seen: HashMap<String, usize> = HashMap::new();
    for n in &list {
        *seen.entry(n.type_name.clone()).or_default() += 1;
    }
    let many = std::mem::take(&mut seen);
    list.into_iter()
        .map(|n| {
            let nth = seen.entry(n.type_name.clone()).or_default();
            let at = *nth;
            *nth += 1;
            let label = if !n.name.trim().is_empty() {
                n.name.clone()
            } else {
                let kind = node_spec(&n.type_name).map_or(n.type_name.as_str(), |s| s.title);
                if many.get(&n.type_name).is_some_and(|c| *c > 1) {
                    format!("{kind} {}", at + 1)
                } else {
                    kind.to_owned()
                }
            };
            Part {
                id: n.id,
                type_name: n.type_name,
                label,
                name: n.name,
                nth: at,
            }
        })
        .collect()
}

/// A parameter a lane moves.
#[derive(Clone, Debug)]
pub(super) struct Moved {
    pub part: Part,
    pub spec: &'static ParamSpec,
    pub automation: Automation,
    /// What the patch has for it.
    pub base: f32,
}

/// A stored value as the number a lane has for it.
pub(super) fn as_number(v: &Value) -> Option<f32> {
    match v {
        Value::Bool(on) => Some(*on as u8 as f32),
        v => v.as_f64().map(|x| x as f32).filter(|x| x.is_finite()),
    }
}

/// The parameter `key` of the node `id` in a patch, or why a lane cannot move it.
pub(super) fn parameter(doc: &PatchDoc, slot: u8, id: &str, key: &str) -> Res<Moved> {
    let part = parts(doc)
        .into_iter()
        .find(|p| p.id == id)
        .ok_or_else(|| format!("instrument {slot} has no node {id}"))?;
    let spec = node_spec(&part.type_name)
        .and_then(|s| s.param(key))
        .ok_or_else(|| format!("{} has no parameter '{key}'", part.label))?;
    let automation = automation(&part.type_name, spec)
        .ok_or_else(|| format!("{} of {} cannot be automated", spec.label, part.label))?;
    let base = base_of(doc, id, spec);
    Ok(Moved {
        part,
        spec,
        automation,
        base,
    })
}

/// Where a parameter is without a lane: where a macro has it, or else its own value.
pub(super) fn base_of(doc: &PatchDoc, id: &str, spec: &ParamSpec) -> f32 {
    let own = || as_number(&doc.get_param(id, spec.key).ok()?);
    doc.macro_effect_value(id, spec.key)
        .or_else(own)
        .unwrap_or(spec.default as f32)
}

/// Where the parameter `(id, key)` of the patch `old` is in `new`: the same node, else one of
/// its type and name, else the one with its number among the type.
fn follow(old: &[Part], new: &[Part], id: &str) -> Option<Result<String, String>> {
    let was = old.iter().find(|p| p.id == id)?;
    let same_type = || new.iter().filter(|p| p.type_name == was.type_name);
    let found = same_type()
        .find(|p| p.id == was.id)
        .or_else(|| same_type().find(|p| !was.name.trim().is_empty() && p.name == was.name))
        .or_else(|| same_type().find(|p| p.nth == was.nth));
    Some(
        found
            .map(|p| p.id.clone())
            .ok_or_else(|| format!("the new instrument has nothing like {}", was.label)),
    )
}

impl NativeDoc {
    pub(super) fn lanes_ref(&self, pattern: usize, channel: usize) -> Option<&Arc<Lanes>> {
        self.song
            .patterns
            .get(pattern)?
            .tracks
            .get(channel)?
            .lanes
            .as_ref()
    }

    /// Puts the lanes of a track under a new `rev` (none left is no lanes), and records it.
    /// What the file had there that could not be read as lanes goes. So does an unread lane
    /// beside one that is no longer there: a second lane for one target is unread for being
    /// second, and the next time the file is opened it would be played.
    pub(super) fn put_lanes(&mut self, pattern: usize, channel: usize, mut lanes: Lanes) -> u64 {
        self.ensure_track(pattern, channel);
        if let Some(held) = self.lanes_ref(pattern, channel).cloned() {
            for old in &held.list {
                if lanes.lane(&old.target).is_none() {
                    lanes.drop_kept(&old.target.to_string());
                }
            }
        }
        let lanes = (lanes.len() > 0).then(|| {
            Arc::new(Lanes {
                rev: self.counters.rev(),
                ..lanes
            })
        });
        let rev = lanes.as_ref().map_or(0, |l| l.rev);
        self.change(Change::Lanes {
            pattern,
            track: channel,
            lanes,
            kept: None,
        });
        rev
    }

    /// The parameter a lane's target names in the song's instruments, or why there is none.
    /// Only for a parameter target.
    pub(super) fn moved_parameter(&self, target: &Target) -> Res<Moved> {
        let Target::Param { slot, node, key } = target else {
            return Err(format!("{target} is no parameter of an instrument"));
        };
        let filled = self
            .song
            .slot_index(*slot as u32)
            .is_some_and(|i| self.song.slots[i].is_filled());
        if !filled {
            return Err(format!("instrument {slot} is empty"));
        }
        self.with_patch(*slot as usize, |doc| parameter(doc, *slot, node, key))?
    }

    /// The instruments the cells of a track name, in any pattern, and those its clips play in
    /// other patterns than `pattern` and its recordings in all.
    fn slots_of_track(&self, pattern: usize, channel: usize) -> (BTreeSet<u8>, BTreeSet<u8>) {
        let (mut cells, mut clips) = (BTreeSet::new(), BTreeSet::new());
        for (p, track) in self
            .song
            .patterns
            .iter()
            .enumerate()
            .filter_map(|(i, p)| Some((i, p.tracks.get(channel)?)))
        {
            let named = track
                .entries
                .iter()
                .filter_map(|e| e.instrument.as_deref().and_then(parse_instrument))
                .filter_map(|n| u8::try_from(n).ok().filter(|n| *n > 0));
            cells.extend(named);
            clips.extend(
                track
                    .clip
                    .as_ref()
                    .filter(|_| p != pattern)
                    .map(|c| c.instrument),
            );
        }
        clips.extend(self.audio_slot(channel));
        (cells, clips)
    }

    /// Why a lane does nothing, if it does: its parameter is not there or cannot be
    /// automated, or the track does not play its instrument.
    pub fn lane_problem(&self, pattern: usize, channel: usize, target: &Target) -> Option<String> {
        let slot = target.slot()?;
        if let Err(why) = self.moved_parameter(target) {
            return Some(why);
        }
        let here = self.clip_ref(pattern, channel).map(|c| c.instrument);
        if here == Some(slot) || self.audio_slot(channel) == Some(slot) {
            return None;
        }
        let (cells, clips) = self.slots_of_track(pattern, channel);
        let plays = cells.contains(&slot) || (here.is_none() && clips.contains(&slot));
        // (A track that plays nothing yet is a track in the making.)
        let nothing = here.is_none() && cells.is_empty() && clips.is_empty();
        (!plays && !nothing).then(|| format!("the track does not play instrument {slot}"))
    }

    /// A point's value for a target: in its range, and whole where the target steps.
    fn point_value(&self, target: &Target, moved: Option<&Moved>, v: &Value) -> Res<f32> {
        let Some(m) = moved else {
            let (min, max, _) = target.range().unwrap_or((f32::MIN, f32::MAX, 0.0));
            return number_of("value", v, min, max);
        };
        let spec = m.spec;
        if let (ParamKind::Enum, Some(name)) = (spec.kind, v.as_str()) {
            return spec
                .options
                .iter()
                .position(|o| *o == name)
                .map(|i| i as f32)
                .ok_or_else(|| format!("{} has no option '{name}'", spec.label));
        }
        let v = match v {
            Value::Bool(on) if spec.kind == ParamKind::Bool => json!(*on as u8),
            v => v.clone(),
        };
        let value = number_of("value", &v, spec.min as f32, spec.max as f32)?;
        if spec.kind != ParamKind::Float && value.fract() != 0.0 {
            return Err(format!("value {} is not whole", brief(&v)));
        }
        Ok(value)
    }

    /// Adds, changes and removes points of one lane in one go. The first point makes the
    /// lane; without points it is gone. Of two points on one tick the one named last stays.
    pub fn edit_lane(
        &mut self,
        pattern: usize,
        channel: usize,
        edit: &LaneEdit,
    ) -> Res<(LaneEdited, Changes)> {
        self.check_track(pattern, channel)?;
        let ticks = self.pattern_ticks(pattern)?;
        let target = &edit.target;
        let held = self.lanes_ref(pattern, channel).cloned();
        let old = held.as_ref().and_then(|l| l.lane(target));
        let points: &[Point] = old.map_or(&[], |l| &l.points);

        // What a value means: a lane whose parameter is gone can lose points and be moved
        // in time, but takes no values.
        let moved = match target {
            Target::Param { .. } => Some(self.moved_parameter(target)),
            _ => None,
        };
        let moved = match moved {
            None => None,
            Some(Ok(m)) => Some(m),
            Some(Err(why)) if edit.add.is_empty() && edit.set.iter().all(|s| s.value.is_none()) => {
                debug_assert!(!why.is_empty());
                None
            }
            Some(Err(why)) => return Err(why),
        };
        let steps = moved
            .as_ref()
            .is_some_and(|m| m.automation == Automation::Step);
        // The named points, each with its place among them.
        let mut named: Vec<Point> = Vec::with_capacity(edit.set.len() + edit.add.len());
        let change = |p: &mut Point, set: &PointSet, what: String| -> Res<()> {
            let refuse = |e: String| format!("{what}: {e}");
            if let Some(tick) = set.tick {
                if tick as u32 >= ticks {
                    return Err(refuse(format!(
                        "tick {tick} is past the end of the pattern ({ticks} ticks)"
                    )));
                }
                p.tick = tick;
            }
            if let Some(v) = &set.value {
                p.value = self
                    .point_value(target, moved.as_ref(), v)
                    .map_err(refuse)?;
            }
            if let Some(curve) = set.curve {
                if !(-1.0..=1.0).contains(&curve) {
                    return Err(refuse(format!("curve {curve} is not -1 to 1")));
                }
                if steps && curve != 0.0 {
                    return Err(refuse(format!("{target} moves in steps, it has no curve")));
                }
                p.curve = curve;
                p.hold = p.hold && curve == 0.0;
            }
            if let Some(hold) = set.hold {
                p.hold = hold;
            }
            p.hold |= steps;
            if p.hold {
                p.curve = 0.0;
            }
            Ok(())
        };
        let place = |id: u32| points.iter().position(|p| p.id == id);
        let mut gone = vec![false; points.len()];
        for id in &edit.remove {
            let at = place(*id).ok_or_else(|| format!("the lane has no point {id}"))?;
            gone[at] = true;
        }
        let mut set_at: HashMap<u32, usize> = HashMap::new();
        for set in &edit.set {
            let at = place(set.id).ok_or_else(|| format!("the lane has no point {}", set.id))?;
            let n = match set_at.get(&set.id) {
                Some(n) => *n,
                None if gone[at] => {
                    return Err(format!("point {} is both changed and removed", set.id))
                }
                None => {
                    gone[at] = true;
                    named.push(points[at]);
                    set_at.insert(set.id, named.len() - 1);
                    named.len() - 1
                }
            };
            change(&mut named[n], set, format!("point {}", set.id))?;
        }
        let mut counters = self.counters;
        let mut ids = Vec::with_capacity(edit.add.len());
        for (i, set) in edit.add.iter().enumerate() {
            let mut p = Point {
                id: counters.id(),
                ..Point::default()
            };
            change(&mut p, set, format!("point {i} of 'add'"))?;
            ids.push(p.id);
            named.push(p);
        }

        // By tick; on one tick the last named wins over the others and over the old ones.
        let mut all: Vec<(Point, usize)> = points
            .iter()
            .zip(&gone)
            .filter(|(p, gone)| {
                let cut = edit
                    .replace
                    .is_some_and(|(a, b)| (a..b).contains(&(p.tick as u32)));
                !**gone && !cut
            })
            .map(|(p, _)| (*p, 0))
            .collect();
        all.extend(named.into_iter().enumerate().map(|(i, p)| (p, i + 1)));
        all.sort_by_key(|(p, n)| (p.tick, *n));
        let mut after: Vec<Point> = Vec::with_capacity(all.len());
        for (p, _) in all {
            if after.last().is_some_and(|l| l.tick == p.tick) {
                let lost = after.pop().map_or(0, |l| l.id);
                if let Some(id) = ids.iter_mut().find(|id| **id == lost) {
                    *id = 0;
                }
            }
            after.push(p);
        }
        if after.len() > MAX_LANE_POINTS && after.len() > points.len() {
            return Err(format!(
                "a lane holds {MAX_LANE_POINTS} points, this would make {}",
                after.len()
            ));
        }
        let more = after.len().saturating_sub(points.len());
        if more > 0 && self.song.note_and_point_count().1 + more > MAX_SONG_POINTS {
            return Err(format!("a song holds {MAX_SONG_POINTS} points in lanes"));
        }

        let count = after.len();
        let off = edit.off.unwrap_or_else(|| old.is_some_and(|l| l.off));
        let same = match old {
            None => count == 0,
            Some(l) => {
                l.off == off
                    && l.points == after
                    && l.points.iter().zip(&after).all(|(a, b)| a.id == b.id)
            }
        };
        let mut lanes = held.as_deref().cloned().unwrap_or_default();
        let rev = lanes.rev;
        if !same {
            match lanes.list.iter().position(|l| l.target == *target) {
                Some(at) if count == 0 => lanes.take(at),
                Some(at) => {
                    lanes.list[at].points = after;
                    lanes.list[at].off = off;
                }
                None => {
                    // One of the file's for the same target that could not be read gives way.
                    lanes.drop_kept(&target.to_string());
                    if lanes.len() >= MAX_LANES {
                        return Err(format!("a track holds {MAX_LANES} lanes in a pattern"));
                    }
                    self.room_for_target(channel, target)?;
                    lanes.list.push(Lane {
                        points: after,
                        off,
                        ..Lane::new(target.clone())
                    });
                }
            }
        }
        let (rev, changes) = self.edit(|d| {
            if same {
                return Ok(rev);
            }
            d.counters = counters;
            Ok(d.put_lanes(pattern, channel, lanes))
        })?;
        Ok((LaneEdited { ids, count, rev }, changes))
    }

    /// Refuses a further parameter of an instrument on a track that moves as many as it may.
    fn room_for_target(&self, channel: usize, target: &Target) -> Res<()> {
        let Some(slot) = target.slot() else {
            return Ok(());
        };
        let mut moved: BTreeSet<&Target> = self
            .song
            .patterns
            .iter()
            .filter_map(|p| p.tracks.get(channel)?.lanes.as_ref())
            .flat_map(|l| &l.list)
            .map(|l| &l.target)
            .filter(|t| t.slot() == Some(slot))
            .collect();
        moved.insert(target);
        if moved.len() > MAX_PARAM_TARGETS {
            return Err(format!(
                "a track moves at most {MAX_PARAM_TARGETS} parameters of one instrument"
            ));
        }
        Ok(())
    }

    /// Removes a lane by its target's text, in one pattern or in every pattern of the track
    /// (one that could not be read too). Returns how many went.
    pub fn clear_lane(
        &mut self,
        pattern: Option<usize>,
        channel: usize,
        target: &str,
    ) -> Res<(usize, Changes)> {
        let patterns = match pattern {
            Some(p) => p..p + 1,
            None => 0..self.song.patterns.len(),
        };
        self.check_track(patterns.start, channel)?;
        let (removed, changes) = self.edit(|d| {
            let mut removed = 0;
            for p in patterns {
                let Some(held) = d.lanes_ref(p, channel) else {
                    continue;
                };
                let mut lanes = (**held).clone();
                if let Some(at) = lanes
                    .list
                    .iter()
                    .position(|l| l.target.to_string() == target)
                {
                    lanes.take(at);
                }
                lanes.drop_kept(target);
                if lanes.len() < held.len() {
                    removed += held.len() - lanes.len();
                    d.put_lanes(p, channel, lanes);
                }
            }
            Ok(removed)
        })?;
        Ok((removed, changes))
    }

    // ----- lanes that follow -----------------------------------------------------------------

    fn parts_of(&self, slot: u8) -> Vec<Part> {
        self.with_patch(slot as usize, parts).unwrap_or_default()
    }

    /// A clip went from instrument `from` to `to`: the pattern's lanes on this track that
    /// move `from` go to the same parameters of `to`.
    pub(super) fn lanes_follow_clip(
        &mut self,
        pattern: usize,
        channel: usize,
        from: u8,
        to: u8,
    ) -> Remap {
        let mut remap = Remap::default();
        let concerned = self
            .lanes_ref(pattern, channel)
            .is_some_and(|l| l.list.iter().any(|l| l.target.slot() == Some(from)));
        if concerned {
            let (old, new) = (self.parts_of(from), self.parts_of(to));
            self.remap_lanes(pattern, channel, (from, to), &old, &new, &mut remap);
        }
        remap
    }

    /// The patch of instrument `slot` was another one, with the parts `old`: its lanes in the
    /// whole song go to the same parameters of the new one.
    pub(super) fn lanes_follow_patch(&mut self, slot: u8, old: &[Part]) -> Remap {
        let mut remap = Remap::default();
        let new = self.parts_of(slot);
        if new == old {
            return remap;
        }
        for p in 0..self.song.patterns.len() {
            for t in 0..self.song.patterns[p].tracks.len() {
                self.remap_lanes(p, t, (slot, slot), old, &new, &mut remap);
            }
        }
        remap
    }

    /// The parameter of instrument `slot` that is what `target` is of its own, if there is one.
    pub(super) fn same_parameter(&self, target: &Target, slot: u8) -> Option<Target> {
        let Target::Param {
            slot: from,
            node,
            key,
        } = target
        else {
            return None;
        };
        let id = follow(&self.parts_of(*from), &self.parts_of(slot), node)?.ok()?;
        Some(Target::Param {
            slot,
            node: Arc::from(id),
            key: key.clone(),
        })
    }

    /// Whether any lane of the song moves a parameter of this instrument.
    pub(super) fn has_lanes_of(&self, slot: u8) -> bool {
        self.song
            .patterns
            .iter()
            .flat_map(|p| &p.tracks)
            .filter_map(|t| t.lanes.as_ref())
            .flat_map(|l| &l.list)
            .any(|l| l.target.slot() == Some(slot))
    }

    /// The parts of an instrument if lanes move it, to follow them afterwards.
    pub(super) fn parts_with_lanes(&self, slot: u8) -> Option<Vec<Part>> {
        self.has_lanes_of(slot).then(|| self.parts_of(slot))
    }

    fn remap_lanes(
        &mut self,
        pattern: usize,
        channel: usize,
        (from, to): (u8, u8),
        old: &[Part],
        new: &[Part],
        remap: &mut Remap,
    ) {
        let Some(held) = self.lanes_ref(pattern, channel) else {
            return;
        };
        // Where each lane wants to go (`None`: it stays).
        let mut wants: Vec<Option<Target>> = Vec::with_capacity(held.list.len());
        for lane in &held.list {
            let was = &lane.target;
            let found = match was {
                Target::Param { slot, node, key } if *slot == from => {
                    // (A lane that moved nothing before is no loss of this change.)
                    follow(old, new, node).map(|id| (id, key))
                }
                _ => None,
            };
            wants.push(match found {
                None => None,
                Some((Err(why), _)) => {
                    remap.note_left(was, why);
                    None
                }
                Some((Ok(id), key)) => Some(Target::Param {
                    slot: to,
                    node: Arc::from(id),
                    key: key.clone(),
                })
                .filter(|t| t != was),
            });
        }
        // No more parameters of an instrument than a track may move.
        let new_one = |t: &Target| self.room_for_target(channel, t).is_err();
        for (lane, want) in held.list.iter().zip(&mut wants) {
            if from != to && want.as_ref().is_some_and(new_one) {
                *want = None;
                remap.note_left(
                    &lane.target,
                    format!(
                        "a track moves at most {MAX_PARAM_TARGETS} parameters of one instrument"
                    ),
                );
            }
        }
        // Two cannot be one: the later one stays where it was, which may push out another.
        let place = |wants: &[Option<Target>], i: usize| -> Target {
            wants[i]
                .clone()
                .unwrap_or_else(|| held.list[i].target.clone())
        };
        loop {
            let clash = (0..wants.len()).rev().find(|&i| {
                wants[i].is_some()
                    && (0..wants.len()).any(|j| {
                        j != i
                            && (j < i || wants[j].is_none())
                            && place(&wants, j) == place(&wants, i)
                    })
            });
            let Some(i) = clash else { break };
            if let Some(target) = wants[i].take() {
                remap.note_left(
                    &held.list[i].target,
                    format!("there is a lane for {target} already"),
                );
            }
        }
        if wants.iter().all(Option::is_none) {
            return;
        }
        let mut lanes = (**held).clone();
        for (lane, target) in lanes.list.iter_mut().zip(wants) {
            if let Some(target) = target {
                remap.note_moved(&lane.target, &target);
                lane.target = target;
            }
        }
        self.put_lanes(pattern, channel, lanes);
    }

    // ----- as operations -----------------------------------------------------------------------

    pub(super) fn op_edit_lane(&mut self, op: &Value) -> Res<Value> {
        fields::only(
            op,
            &[
                "pattern", "channel", "target", "add", "set", "remove", "replace", "off",
            ],
        )?;
        let (pattern, channel) = (fields::index(op, "pattern")?, fields::index(op, "channel")?);
        let mut edit = LaneEdit::new(fields::target(op)?);
        let each = |i: usize, key: &str, e: String| format!("point {i} of '{key}': {e}");
        let add = fields::list(op, "add")?;
        if add.len() > MAX_LANE_POINTS {
            return Err(format!("a lane holds {MAX_LANE_POINTS} points"));
        }
        for (i, v) in add.iter().enumerate() {
            edit.add
                .push(point_to_add(v).map_err(|e| each(i, "add", e))?);
        }
        for (i, v) in fields::list(op, "set")?.iter().enumerate() {
            edit.set
                .push(point_to_set(v).map_err(|e| each(i, "set", e))?);
        }
        edit.remove = fields::ids(op, "remove")?;
        edit.off = fields::opt_switch(op, "off")?;
        edit.replace = match fields::list(op, "replace")? {
            [] => None,
            [a, b] => {
                let most = (MAX_PATTERN_ROWS * TICKS_PER_ROW) as i64;
                Some((
                    fields::whole_of("'replace'", a, 0, most)? as u32,
                    fields::whole_of("'replace'", b, 0, most)? as u32,
                ))
            }
            _ => return Err("'replace' is {from tick, to tick}".to_owned()),
        };
        let (done, changes) = self.edit_lane(pattern, channel, &edit)?;
        Ok(json!({
            "ids": done.ids,
            "count": done.count,
            "lane": {"pattern": pattern, "channel": channel, "rev": done.rev},
            "changed": changes.to_json(),
        }))
    }

    pub(super) fn op_clear_lane(&mut self, op: &Value) -> Res<Value> {
        fields::only(op, &["pattern", "channel", "target"])?;
        let target = crate::edit::json::req_str(op, "target")?;
        let (removed, changes) = self.clear_lane(
            fields::opt_index(op, "pattern")?,
            fields::index(op, "channel")?,
            target,
        )?;
        Ok(json!({"removed": removed, "changed": changes.to_json()}))
    }
}
