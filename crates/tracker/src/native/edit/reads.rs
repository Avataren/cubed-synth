//! The reads a view draws from: what changed (`revs`), a track's notes, its lanes, what can
//! be automated, the mix, and how an instrument is played.
//!
//! Each is a typed call with a `to_json` in the shape a script gets; [`NativeDoc::apply`]
//! runs them too, by the same names. Notes and points come as one flat list of numbers with
//! a `stride`.

use std::collections::{BTreeSet, HashSet};
use std::sync::Arc;

use cubed_dsp::catalog::{automation, node_spec, Automation, ParamKind};
use cubed_dsp::patch_edit::PatchDoc;
use serde::Deserialize;
use serde_json::value::RawValue;
use serde_json::{json, Map, Value};

use super::convert::lane_number;
use super::lanes::{base_of, parts, Moved, Part};
use super::NativeDoc;
use crate::edit::json::Res;
use crate::native::clip::Note;
use crate::native::clip::RETURN_FIELDS;
use crate::native::{Kit, NativeNote, Output, Playing, Strip, Target, SLOT_COUNT};

/// The most values of a [`lane_curve`](NativeDoc::lane_curve).
const MAX_CURVE: usize = 8192;

/// How an instrument is played and what kit it is, read once for a patch text.
#[derive(Debug, Default)]
pub(crate) struct Sound {
    pub playing: Option<Playing>,
    pub kit: Option<Arc<Kit>>,
    /// Why one of them cannot be read.
    pub problems: Vec<String>,
}

impl Sound {
    pub(super) fn read(patch: &str) -> Sound {
        #[derive(Deserialize)]
        struct Keys<'a> {
            #[serde(default, borrow)]
            playing: Option<&'a RawValue>,
            #[serde(default, borrow)]
            kit: Option<&'a RawValue>,
        }
        let mut sound = Sound::default();
        let Ok(keys) = serde_json::from_str::<Keys>(patch) else {
            return sound;
        };
        if let Some(raw) = keys.playing.filter(|r| r.get() != "null") {
            sound.set_playing(
                serde_json::from_str::<Value>(raw.get())
                    .map_err(|e| e.to_string())
                    .and_then(|v| Playing::read(&v)),
            );
        }
        if let Some(raw) = keys.kit.filter(|r| r.get() != "null") {
            match Kit::read(raw.get()) {
                Ok(k) => sound.kit = Some(Arc::new(k)),
                Err(e) => sound.problems.push(format!(
                    "its \"kit\" cannot be read ({e}) and is kept but not used"
                )),
            }
        }
        sound
    }

    fn set_playing(&mut self, read: Result<Playing, String>) {
        match read {
            Ok(p) => self.playing = Some(p),
            Err(e) => self.problems.push(format!(
                "its \"playing\" cannot be read ({e}) and is kept but not used"
            )),
        }
    }

    /// The same kit in a patch whose `playing` was edited.
    pub(super) fn played_as(&self, playing: &Value) -> Sound {
        let mut sound = Sound {
            playing: None,
            kit: self.kit.clone(),
            problems: self.problems.clone(),
        };
        sound.problems.retain(|p| p.starts_with("its \"kit\""));
        if !playing.is_null() {
            sound.set_playing(Playing::read(playing));
        }
        sound
    }
}

/// The notes of a track: its clip, or its cells as notes.
#[derive(Clone, Debug, PartialEq)]
pub struct TrackNotes {
    /// `"clip"`, `"cells"` (heard from the cells: ids are 0) or `"empty"`.
    pub kind: &'static str,
    /// The clip's, or the one most of the cells' notes play.
    pub instrument: Option<u8>,
    /// The clip's: how much of the velocities its patch is told ([`NoteClip::touch`]).
    ///
    /// [`NoteClip::touch`]: crate::native::NoteClip::touch
    pub touch: Option<f32>,
    /// The clip's `rev`; 0 without one.
    pub rev: u64,
    /// The pattern's length.
    pub ticks: u32,
    /// By tick, then pitch, then string.
    pub notes: Vec<Note>,
    /// Notes that start at or past the pattern's end.
    pub beyond: usize,
    /// Notes in the cells of a track that has a clip: they play too.
    pub cell_notes: usize,
}

impl TrackNotes {
    /// How the notes are played that say so, by their ids: what is not in the flat list.
    pub fn plays(&self) -> impl Iterator<Item = (u32, Value)> + '_ {
        let with = self.notes.iter().filter(|n| !n.play.is_plain());
        with.map(|n| (n.id, n.play.to_json()))
    }

    /// Numbers a note has in [`flat`](Self::flat): id, tick, length, pitch, velocity, mute.
    pub const STRIDE: usize = 6;

    pub fn flat(&self) -> impl ExactSizeIterator<Item = [u32; Self::STRIDE]> + '_ {
        self.notes.iter().map(|n| {
            [
                n.id,
                n.tick as u32,
                n.len as u32,
                n.pitch as u32,
                n.vel as u32,
                n.mute as u32,
            ]
        })
    }

    pub fn to_json(&self) -> Value {
        json!({
            "kind": self.kind,
            "instrument": self.instrument,
            "touch": self.touch.map(lane_number),
            "rev": self.rev,
            "ticks": self.ticks,
            "count": self.notes.len(),
            "stride": Self::STRIDE,
            "beyond": self.beyond,
            "cell_notes": self.cell_notes,
            "notes": self.flat().flatten().map(Value::from).collect::<Vec<_>>(),
            "play": self.plays().map(|(id, play)| (id.to_string(), play)).collect::<Map<_, _>>(),
        })
    }
}

/// Something a lane can move, for a menu and a scale.
#[derive(Clone, Debug, PartialEq)]
pub struct TargetView {
    pub target: String,
    /// `Volume`, `Macro 1` or the macro's own name, `Cutoff`. In a lane also the node:
    /// `Filter 1 · Cutoff`.
    pub name: String,
    pub unit: &'static str,
    pub min: f32,
    pub max: f32,
    /// `"linear"` or `"log"`.
    pub curve: &'static str,
    /// It moves in steps: a point holds until the next.
    pub step: bool,
    /// What it is without a lane, and what an untouched one is.
    pub base: f32,
    pub default: f32,
    /// The names of a choice's values, 0 on.
    pub options: &'static [&'static str],
    /// What a macro moves in the patch.
    pub moves: Option<String>,
    /// Patterns in which the track has a lane for it.
    pub used: usize,
}

impl TargetView {
    pub fn to_json(&self) -> Value {
        let mut v = json!({
            "target": self.target,
            "name": self.name,
            "unit": self.unit,
            "min": lane_number(self.min),
            "max": lane_number(self.max),
            "curve": self.curve,
            "step": self.step,
            "base": lane_number(self.base),
            "default": lane_number(self.default),
            "used": self.used,
        });
        if !self.options.is_empty() {
            v["options"] = json!(self.options);
        }
        if let Some(moves) = &self.moves {
            v["moves"] = json!(moves);
        }
        v
    }

    fn of_track(target: Target, name: String, unit: &'static str, base: f32) -> TargetView {
        let (min, max, default) = target.range().unwrap_or((0.0, 1.0, 0.0));
        TargetView {
            target: target.to_string(),
            name,
            unit,
            min,
            max,
            curve: "linear",
            step: false,
            base,
            default,
            options: &[],
            moves: None,
            used: 0,
        }
    }

    fn of_parameter(target: &Target, name: String, m: &Moved) -> TargetView {
        TargetView {
            target: target.to_string(),
            name,
            unit: m.spec.unit,
            min: m.spec.min as f32,
            max: m.spec.max as f32,
            curve: m.spec.curve.name(),
            step: m.automation == Automation::Step,
            base: m.base,
            default: m.spec.default as f32,
            options: if m.spec.kind == ParamKind::Enum {
                m.spec.options
            } else {
                &[]
            },
            moves: None,
            used: 0,
        }
    }
}

/// Targets that belong together.
#[derive(Clone, Debug, PartialEq)]
pub struct TargetGroup {
    /// `Track`, `Macros` or the node's name.
    pub group: String,
    /// The node's id and type.
    pub node: Option<(String, String)>,
    pub targets: Vec<TargetView>,
}

impl TargetGroup {
    pub fn to_json(&self) -> Value {
        let mut v = json!({
            "group": self.group,
            "targets": self.targets.iter().map(TargetView::to_json).collect::<Vec<_>>(),
        });
        if let Some((id, kind)) = &self.node {
            v["node"] = json!(id);
            v["type"] = json!(kind);
        }
        v
    }
}

/// A lane of a track in a pattern, with what a view needs to draw it.
#[derive(Clone, Debug, PartialEq)]
pub struct LaneView {
    /// `used` counts nothing here.
    pub about: TargetView,
    pub off: bool,
    pub points: Vec<crate::native::Point>,
    /// Why it does nothing, if it does.
    pub problem: Option<String>,
    /// The file's lane cannot be read: it is there with its target's text and no points, and
    /// `clear_lane` removes it.
    pub unreadable: bool,
}

impl LaneView {
    /// Numbers a point has in the flat list: id, tick, value, hold, curve.
    pub const STRIDE: usize = 5;

    pub fn to_json(&self) -> Value {
        let mut v = self.about.to_json();
        if let Some(map) = v.as_object_mut() {
            map.remove("used");
        }
        v["off"] = json!(self.off);
        v["stride"] = json!(Self::STRIDE);
        v["points"] = self
            .points
            .iter()
            .flat_map(|p| {
                [
                    json!(p.id),
                    json!(p.tick),
                    lane_number(p.value),
                    json!(p.hold as u8),
                    lane_number(p.curve),
                ]
            })
            .collect();
        if let Some(problem) = &self.problem {
            v["problem"] = json!(problem);
        }
        if self.unreadable {
            v["unreadable"] = json!(true);
        }
        v
    }
}

/// How an instrument is played, the defaults filled in.
#[derive(Clone, Debug, PartialEq)]
pub struct PlaySettings {
    /// The patch says so itself (else this is what having no `playing` means).
    pub own: bool,
    pub playing: Playing,
    /// The patch has a `playing` that cannot be read.
    pub problem: Option<String>,
}

impl PlaySettings {
    pub fn to_json(&self) -> Value {
        let p = &self.playing;
        let mut v = json!({
            "own": self.own,
            "gain": lane_number(p.gain),
            "polyphony": p.polyphony,
            "dynamics": lane_number(p.dynamics),
            "one_shot": p.one_shot,
            "mono": p.mono,
            "legato": p.legato,
            "glide": lane_number(p.glide),
            "transpose": lane_number(p.transpose),
            "reverb": lane_number(p.reverb),
            "chorus": lane_number(p.chorus),
            "vibrato": {
                "rate": lane_number(p.vibrato.rate),
                "depth": lane_number(p.vibrato.depth),
                "delay": lane_number(p.vibrato.delay),
                "wheel": lane_number(p.vibrato.wheel),
            },
        });
        if let Some(gm) = p.gm {
            v["gm"] = json!({"program": gm.program, "bank": [gm.bank.0, gm.bank.1]});
        }
        if let Some(problem) = &self.problem {
            v["problem"] = json!(problem);
        }
        v
    }
}

/// A drum kit as a list of its keys.
#[derive(Clone, Debug, PartialEq)]
pub struct KitView {
    pub kit: Arc<Kit>,
}

impl KitView {
    pub fn to_json(&self) -> Value {
        let keys: Vec<Value> = self
            .kit
            .keys
            .iter()
            .map(|k| {
                json!({
                    "pitch": k.pitch,
                    // A key without a name is called after its sound.
                    "name": if k.name.is_empty() { &k.patch } else { &k.name },
                    "group": k.group,
                    "pan": lane_number(k.pan),
                    "gain": lane_number(k.playing.gain),
                    "note": lane_number(k.note),
                    "one_shot": k.playing.one_shot,
                    "polyphony": k.playing.polyphony,
                    "reverb": lane_number(k.playing.reverb),
                })
            })
            .collect();
        json!({"name": self.kit.name, "program": self.kit.program, "keys": keys})
    }
}

/// What the macros of a patch are called: `editor.macroNames`, else by their number.
fn macro_name(doc: &PatchDoc, i: usize) -> String {
    doc.editor()
        .and_then(|e| e["macroNames"][i].as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map_or_else(|| format!("Macro {}", i + 1), str::to_owned)
}

/// What macro `i` moves: the first few parameters by name.
fn macro_moves(doc: &PatchDoc, parts: &[Part], i: usize) -> Option<String> {
    const SHOWN: usize = 3;
    let routes = doc.macro_routes();
    let names = routes
        .iter()
        .filter(|r| r.macro_index == i)
        .filter_map(|r| {
            let part = parts.iter().find(|p| p.id == r.target_id)?;
            let spec = node_spec(&part.type_name)?;
            let label = spec
                .params
                .iter()
                .find(|p| p.modulated_by == Some(r.target_port))
                .map(|p| p.label)
                .or_else(|| spec.input(r.target_port).map(|p| p.label))
                .unwrap_or(r.target_port.name());
            Some(format!("{} · {label}", part.label))
        });
    let to_effects = doc.macro_effects().into_iter().filter_map(|r| {
        let part = parts
            .iter()
            .find(|p| p.id == r.target_id && r.macro_index == i)?;
        let spec = node_spec(&part.type_name)?;
        let param = spec.params.get(spec.param_index(&r.param)?)?;
        Some(format!("{} · {}", part.label, param.label))
    });
    let names: Vec<String> = names.chain(to_effects).collect();
    let more = names.len().saturating_sub(SHOWN);
    let mut text = names[..names.len() - more].join(", ");
    if more > 0 {
        text.push_str(&format!(" and {more} more"));
    }
    (!text.is_empty()).then_some(text)
}

impl NativeDoc {
    /// The `rev`s of a pattern: the clip's and the lanes' of track 0, of track 1, ..; 0 is
    /// none. A view that keeps these reads again only what differs. (The recorded sound has one
    /// `rev` for the whole song: [`audio_rev`](Self::audio_rev).)
    pub fn revs(&self, pattern: usize) -> Res<Vec<u64>> {
        let p = self.pattern_ref(pattern)?;
        let mut out = Vec::with_capacity(2 * p.tracks.len());
        for t in &p.tracks {
            out.push(t.clip.as_ref().map_or(0, |c| c.rev));
            out.push(t.lanes.as_ref().map_or(0, |l| l.rev));
        }
        out.resize(2 * self.tracks(), 0);
        Ok(out)
    }

    /// A number for each pattern that is another one after every change of it (cells, clips,
    /// lanes, length, name) and after an undo. A picture of a pattern is good as long as its
    /// number is the same.
    pub fn pattern_revisions(&self) -> &[u64] {
        &self.pattern_revs
    }

    /// The notes of a track: the clip's, or for a track of cells what is heard of them, for a
    /// view that shows other tracks behind its own.
    pub fn track_notes(&self, pattern: usize, channel: usize) -> Res<TrackNotes> {
        self.check_track(pattern, channel)?;
        let ticks = self.pattern_ticks(pattern)?;
        if let Some(clip) = self.clip_ref(pattern, channel) {
            return Ok(TrackNotes {
                kind: "clip",
                instrument: Some(clip.instrument),
                touch: Some(clip.touch),
                rev: clip.rev,
                ticks,
                beyond: clip.beyond(ticks),
                cell_notes: self.cell_notes(pattern, channel),
                notes: clip.notes.clone(),
            });
        }
        let heard = self.heard_track(pattern, channel);
        Ok(TrackNotes {
            kind: if self.track_is_empty(pattern, channel) {
                "empty"
            } else {
                "cells"
            },
            instrument: heard.instrument,
            touch: None,
            rev: 0,
            ticks,
            notes: heard.notes,
            beyond: 0,
            cell_notes: 0,
        })
    }

    /// How many cells of a track start a note.
    fn cell_notes(&self, pattern: usize, channel: usize) -> usize {
        let p = &self.song.patterns[pattern];
        let mut rows: HashSet<u32> = HashSet::new();
        for e in p.tracks.get(channel).iter().flat_map(|t| &t.entries) {
            if let Some(row) = e.row_index().filter(|r| *r < p.rows) {
                let note = e.note.as_deref().map(crate::native::parse_note);
                if matches!(note, Some(NativeNote::On(_))) {
                    rows.insert(row);
                } else {
                    rows.remove(&row);
                }
            }
        }
        rows.len()
    }

    /// What `target` is on a track, as a lane's head and scale say it, or why it is nothing.
    fn about(&self, channel: usize, instrument: Option<u8>, target: &Target) -> Res<TargetView> {
        let strip = self.song.strip(channel);
        let track = |name: &str, unit, base| {
            TargetView::of_track(target.clone(), name.to_owned(), unit, base)
        };
        Ok(match target {
            Target::Volume => track("Volume", "", strip.volume),
            Target::Pan => track("Pan", "", strip.pan),
            Target::Pitch => track("Pitch", "st", 0.0),
            Target::Reverb => track("Reverb", "", strip.reverb),
            Target::Chorus => track("Chorus", "", strip.chorus),
            Target::Macro(i) => {
                let i = *i as usize;
                let read = |doc: &PatchDoc| {
                    let mut v = track(&macro_name(doc, i), "", doc.macro_values()[i]);
                    v.moves = macro_moves(doc, &parts(doc), i);
                    v
                };
                instrument
                    .and_then(|n| self.with_patch(n as usize, read).ok())
                    .unwrap_or_else(|| track(&format!("Macro {}", i + 1), "", 0.0))
            }
            Target::Param { .. } => {
                let m = self.moved_parameter(target)?;
                let name = format!("{} · {}", m.part.label, m.spec.label);
                TargetView::of_parameter(target, name, &m)
            }
        })
    }

    /// The instrument a track plays in a pattern: its clip's, else the one its recordings go
    /// through, else the one of its cells.
    fn track_instrument(&self, pattern: usize, channel: usize) -> Option<u8> {
        self.clip_ref(pattern, channel)
            .map(|c| c.instrument)
            .or_else(|| self.audio_slot(channel))
            .or_else(|| self.first_instrument(channel))
    }

    /// The first instrument any clip or cell of a track plays.
    fn first_instrument(&self, channel: usize) -> Option<u8> {
        let tracks = || {
            self.song
                .patterns
                .iter()
                .filter_map(|p| p.tracks.get(channel))
        };
        tracks()
            .find_map(|t| t.clip.as_ref().map(|c| c.instrument))
            .or_else(|| {
                tracks()
                    .flat_map(|t| &t.entries)
                    .filter_map(|e| e.instrument.as_deref())
                    .filter_map(crate::native::parse_instrument)
                    .filter_map(|n| u8::try_from(n).ok())
                    .find(|n| (1..=SLOT_COUNT).contains(&(*n as usize)))
            })
    }

    /// The lanes of a track in a pattern.
    pub fn lanes(&self, pattern: usize, channel: usize) -> Res<(u64, Vec<LaneView>)> {
        self.check_track(pattern, channel)?;
        let instrument = self.track_instrument(pattern, channel);
        let unread = |target: String, why: String| LaneView {
            about: TargetView {
                name: if target.is_empty() {
                    "Unknown".to_owned()
                } else {
                    target.clone()
                },
                target,
                ..TargetView::of_track(Target::Macro(0), String::new(), "", 0.0)
            },
            off: false,
            points: Vec::new(),
            problem: Some(why),
            unreadable: false,
        };
        let mut out = Vec::new();
        let Some(lanes) = self.lanes_ref(pattern, channel) else {
            return Ok((0, out));
        };
        for lane in &lanes.list {
            let mut view = match self.about(channel, instrument, &lane.target) {
                Ok(about) => LaneView {
                    about,
                    off: false,
                    points: Vec::new(),
                    problem: self.lane_problem(pattern, channel, &lane.target),
                    unreadable: false,
                },
                Err(why) => {
                    // Nothing says what it was: its own points give it a scale.
                    let mut view = unread(lane.target.to_string(), why);
                    let values = || lane.points.iter().map(|p| p.value);
                    view.about.min = values().fold(f32::INFINITY, f32::min).min(0.0);
                    view.about.max = values().fold(f32::NEG_INFINITY, f32::max).max(1.0);
                    view
                }
            };
            view.off = lane.off;
            view.points = lane.points.clone();
            out.push(view);
        }
        for (_, kept) in &lanes.kept {
            let why = kept.why().unwrap_or("it says nothing");
            let mut view = unread(kept.target(), format!("it cannot be read ({why})"));
            view.unreadable = true;
            out.push(view);
        }
        Ok((lanes.rev, out))
    }

    /// `count` values of a target, evenly from tick `tick0` to `tick1`, as it is heard (without
    /// the few milliseconds a jump takes): its lane's, or what it is at rest.
    pub fn lane_curve(
        &self,
        (pattern, channel): (usize, usize),
        target: &Target,
        (tick0, tick1): (usize, usize),
        count: usize,
    ) -> Res<Vec<f32>> {
        self.check_track(pattern, channel)?;
        let ticks = self.pattern_ticks(pattern)? as usize;
        if tick0 > tick1 || tick1 > ticks {
            return Err(format!(
                "ticks {tick0} to {tick1} are not inside 0 to {ticks}"
            ));
        }
        if !(1..=MAX_CURVE).contains(&count) {
            return Err(format!("a curve has 1 to {MAX_CURVE} values, not {count}"));
        }
        let instrument = self.track_instrument(pattern, channel);
        let about = self.about(channel, instrument, target)?;
        let lane = self
            .lanes_ref(pattern, channel)
            .and_then(|l| l.lane(target))
            .filter(|l| !l.off && self.lane_problem(pattern, channel, target).is_none());
        let Some(lane) = lane else {
            return Ok(vec![about.base; count]);
        };
        let spec = match target {
            Target::Param { .. } => Some(self.moved_parameter(target)?.spec),
            _ => None,
        };
        let position = |v: f32| spec.map_or(v, |s| s.position(v));
        let value = |p: f32| spec.map_or(p, |s| s.value_at(p));
        let step = (tick1 - tick0) as f64 / (count - 1).max(1) as f64;
        Ok((0..count)
            .map(|i| {
                let v = lane
                    .value_at(tick0 as f64 + step * i as f64, position, value)
                    .unwrap_or(about.base);
                if about.step {
                    v.round()
                } else {
                    v
                }
            })
            .collect())
    }

    /// Everything a lane can move on a track with an instrument (none: the one its clips or
    /// cells play), in groups for a menu.
    pub fn targets(&self, channel: usize, instrument: Option<usize>) -> Res<Vec<TargetGroup>> {
        if channel >= self.tracks() {
            return Err(format!(
                "track {channel} does not exist (the song has {}; tracks count from 0)",
                self.tracks()
            ));
        }
        let slot = match instrument {
            Some(n) => {
                self.slot_at(n)?;
                Some(n as u8)
            }
            None => (self.audio_slot(channel)).or_else(|| self.first_instrument(channel)),
        };
        let track = [
            Target::Volume,
            Target::Pan,
            Target::Pitch,
            Target::Reverb,
            Target::Chorus,
        ];
        let all = |targets: &[Target]| -> Res<Vec<TargetView>> {
            targets
                .iter()
                .map(|t| self.about(channel, slot, t))
                .collect()
        };
        let macros: Vec<Target> = (0..4).map(Target::Macro).collect();
        let mut groups = vec![
            TargetGroup {
                group: "Track".to_owned(),
                node: None,
                targets: all(&track)?,
            },
            TargetGroup {
                group: "Macros".to_owned(),
                node: None,
                targets: all(&macros)?,
            },
        ];
        if let Some(slot) = slot {
            // (An empty slot has nothing more to move.)
            let nodes = self.with_patch(slot as usize, |doc| node_targets(doc, slot));
            groups.extend(nodes.unwrap_or_default());
        }
        for p in &self.song.patterns {
            let lanes = p.tracks.get(channel).and_then(|t| t.lanes.as_ref());
            for lane in lanes.iter().flat_map(|l| &l.list) {
                let text = lane.target.to_string();
                if let Some(t) = groups
                    .iter_mut()
                    .flat_map(|g| &mut g.targets)
                    .find(|t| t.target == text)
                {
                    t.used += 1;
                }
            }
        }
        Ok(groups)
    }

    /// The song's mix: every track's strip, the output stage and the meter: `{"tracks":
    /// [{"volume", "pan", "reverb", "chorus"}], "returns": {"reverb", "chorus", "style",
    /// "decay", "predelay", "tone"}, "output": null | {"level", "limiter"},
    /// "rows_per_beat", "rows_per_bar", "problem"?}`. A track with effects has its `chain` beside
    /// its strip, and the song's own is `chain` at the top: see `chain_json`.
    pub fn mix(&self) -> Value {
        let strip = |s: Strip| {
            json!({
                "volume": lane_number(s.volume),
                "pan": lane_number(s.pan),
                "reverb": lane_number(s.reverb),
                "chorus": lane_number(s.chorus),
            })
        };
        let back = self.song.returns();
        let mut returns = json!({"style": back.style_name()});
        for ((key, ..), value) in RETURN_FIELDS.iter().zip(back.numbers()) {
            returns[*key] = lane_number(value);
        }
        let meter = self.song.song_meter();
        let mut v = json!({
            "tracks": (0..self.tracks()).map(|t| strip(self.song.strip(t))).collect::<Vec<_>>(),
            "returns": returns,
            "output": self.song.output().map(|o: Output| json!({
                "level": lane_number(o.level),
                "limiter": o.limiter,
            })),
            "rows_per_beat": meter.rows_per_beat,
            "rows_per_bar": meter.rows_per_bar,
        });
        self.put_chains(&mut v);
        if let Some(why) = self.song.kept_studio().and_then(|k| k.why()) {
            v["problem"] = json!(format!("the song's studio cannot be read ({why})"));
        }
        v
    }

    /// The `playing` and the kit of the slot at `index`, if it has a patch.
    pub(super) fn sound(&self, index: usize) -> Option<Arc<Sound>> {
        // (Few patch edits touch them: the text of a patch being edited says them too, unless
        // the working document has its own.)
        if let Some(w) = self.work.borrow().get(&index).filter(|w| w.dirty) {
            if let Some(sound) = &w.sound {
                return Some(sound.clone());
            }
        }
        let text = self.slot_text(index)?;
        if let Some((held, sound)) = self.sounds.borrow().get(&index) {
            if Arc::ptr_eq(held, text) {
                return Some(sound.clone());
            }
        }
        let sound = Arc::new(Sound::read(text));
        self.sounds
            .borrow_mut()
            .insert(index, (text.clone(), sound.clone()));
        Some(sound)
    }

    /// How instrument `n` is played by keys and clip notes.
    pub fn play_settings(&self, n: usize) -> Res<PlaySettings> {
        let index = self.filled_slot(n)?;
        let sound = self.sound(index).unwrap_or_default();
        Ok(PlaySettings {
            own: sound.playing.is_some(),
            playing: sound
                .playing
                .clone()
                .unwrap_or_else(|| Playing::absent(self.voices_of(index))),
            problem: sound.problems.first().cloned(),
        })
    }

    /// The drum kit of instrument `n`, if it is one.
    pub fn kit(&self, n: usize) -> Res<Option<KitView>> {
        let index = self.slot_at(n)?;
        Ok(self
            .sound(index)
            .and_then(|s| s.kit.clone())
            .map(|kit| KitView { kit }))
    }

    /// How many engines of their own the song's clips, recordings and automated tracks need: one
    /// for each instrument of a track, or for a kit one for each different sound of it that is
    /// used; and one for an instrument whose cells play on a track with a lane or a moved
    /// strip while another track plays it too. (What the player builds is its own business:
    /// this is for a view that warns before there are too many.)
    pub fn engine_count(&self) -> usize {
        if let Some((revision, count)) = self.engines.get() {
            if revision == self.revision() {
                return count;
            }
        }
        let count = self.count_engines();
        self.engines.set(Some((self.revision(), count)));
        count
    }

    fn count_engines(&self) -> usize {
        let mut parts: BTreeSet<(usize, u8, usize)> = BTreeSet::new();
        let mut moved: BTreeSet<usize> = (0..self.tracks())
            .filter(|t| self.song.strip(*t) != Strip::default())
            .collect();
        for p in &self.song.patterns {
            for (t, track) in p.tracks.iter().enumerate() {
                if track.lanes.as_ref().is_some_and(|l| l.points() > 0) {
                    moved.insert(t);
                }
                let Some(clip) = &track.clip else { continue };
                let kit = self
                    .song
                    .slot_index(clip.instrument as u32)
                    .and_then(|i| self.sound(i))
                    .and_then(|s| s.kit.clone());
                match kit {
                    None => {
                        parts.insert((t, clip.instrument, 0));
                    }
                    Some(kit) => {
                        for n in &clip.notes {
                            let Some(key) = kit.key(n.pitch) else {
                                continue;
                            };
                            // The first key with the same sound stands for all of them.
                            let same = |k: &&crate::native::KitKey| {
                                k.patch == key.patch && k.set == key.set
                            };
                            let first = kit.keys.iter().find(same).map_or(0, |k| k.pitch);
                            parts.insert((t, clip.instrument, first as usize));
                        }
                    }
                }
            }
        }
        for t in self.audio().iter().flat_map(|a| &a.tracks) {
            parts.insert((t.track as usize, t.slot, 0));
        }
        if !moved.is_empty() {
            // Which tracks play an instrument from cells.
            let mut users: Vec<BTreeSet<usize>> = vec![BTreeSet::new(); SLOT_COUNT + 1];
            for p in &self.song.patterns {
                for (t, track) in p.tracks.iter().enumerate() {
                    for e in &track.entries {
                        let n = e
                            .instrument
                            .as_deref()
                            .and_then(crate::native::parse_instrument);
                        if let Some(users) = n.and_then(|n| users.get_mut(n as usize)) {
                            users.insert(t);
                        }
                    }
                }
            }
            for (slot, users) in users
                .iter()
                .enumerate()
                .skip(1)
                .filter(|(_, u)| u.len() > 1)
            {
                for t in users.intersection(&moved) {
                    parts.insert((*t, slot as u8, 0));
                }
            }
        }
        parts.len()
    }
}

/// The parameters of a patch's nodes a lane can move, by node.
fn node_targets(doc: &PatchDoc, slot: u8) -> Vec<TargetGroup> {
    parts(doc)
        .into_iter()
        .filter_map(|part| {
            let spec = node_spec(&part.type_name)?;
            let targets: Vec<TargetView> = spec
                .params
                .iter()
                .filter_map(|p| {
                    let m = Moved {
                        automation: automation(&part.type_name, p)?,
                        base: base_of(doc, &part.id, p),
                        part: part.clone(),
                        spec: p,
                    };
                    // (A node whose id no target can carry has none.)
                    let target = Target::parse(&format!("{slot}/{}/{}", part.id, p.key))?;
                    Some(TargetView::of_parameter(&target, p.label.to_owned(), &m))
                })
                .collect();
            (!targets.is_empty()).then_some(TargetGroup {
                group: part.label,
                node: Some((part.id, part.type_name)),
                targets,
            })
        })
        .collect()
}

/// `{rev, lanes}` as a script gets it.
pub(super) fn lanes_json((rev, lanes): &(u64, Vec<LaneView>)) -> Value {
    json!({
        "rev": rev,
        "lanes": lanes.iter().map(LaneView::to_json).collect::<Vec<_>>(),
    })
}
