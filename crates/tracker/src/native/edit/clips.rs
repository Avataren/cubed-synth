//! The edits of clips: notes, the clip itself, and the commands on notes.

use std::collections::HashSet;
use std::sync::Arc;

use serde_json::{json, Value};

use super::convert::empty_of_cells;
use super::fields::{self, note_to_add, note_to_set};
use super::history::Change;
use super::lanes::Remap;
use super::notes::{edited, Amount, Transform};
use super::{Changes, NativeDoc};
use crate::edit::json::Res;
use crate::native::clip::{MAX_CLIP_NOTES, MAX_SONG_NOTES};
use crate::native::{NoteClip, Play, Reach, MAX_PATTERN_ROWS, SLOT_COUNT, TICKS_PER_ROW};

pub use super::notes::NotesEdit;

/// What an edit of a clip's notes did.
#[derive(Clone, Debug, PartialEq)]
pub struct NotesEdited {
    /// The ids of the notes added, in their order (0: another note of the edit took its
    /// place), or for a command the notes it worked on, as they are afterwards.
    pub ids: Vec<u32>,
    /// Notes in the clip now.
    pub count: usize,
    /// Notes shortened and taken away by the overlap rule.
    pub trimmed: usize,
    pub removed: usize,
    /// The clip's `rev` now.
    pub rev: u64,
}

impl NotesEdited {
    fn to_json(&self, pattern: usize, channel: usize, changes: &Changes) -> Value {
        json!({
            "ids": self.ids,
            "count": self.count,
            "trimmed": self.trimmed,
            "removed": self.removed,
            "clip": {"pattern": pattern, "channel": channel, "rev": self.rev},
            "changed": changes.to_json(),
        })
    }
}

impl NativeDoc {
    /// Refuses a track the song does not have.
    pub(super) fn check_track(&self, pattern: usize, channel: usize) -> Res<()> {
        self.pattern_ref(pattern)?;
        if channel >= self.tracks() {
            return Err(format!(
                "track {channel} does not exist (the song has {}; tracks count from 0)",
                self.tracks()
            ));
        }
        Ok(())
    }

    pub(super) fn clip_ref(&self, pattern: usize, channel: usize) -> Option<&Arc<NoteClip>> {
        self.song
            .patterns
            .get(pattern)?
            .tracks
            .get(channel)?
            .clip
            .as_ref()
    }

    /// Puts a clip on a track (or takes it away) under a new `rev`, and records it. What
    /// the file had there that could not be read goes.
    pub(super) fn put_clip(
        &mut self,
        pattern: usize,
        channel: usize,
        clip: Option<NoteClip>,
    ) -> u64 {
        self.ensure_track(pattern, channel);
        let clip = clip.map(|mut c| {
            c.rev = self.counters.rev();
            Arc::new(c)
        });
        let rev = clip.as_ref().map_or(0, |c| c.rev);
        self.change(Change::Clip {
            pattern,
            track: channel,
            clip,
            kept: None,
        });
        rev
    }

    /// Refuses `more` further notes when the song has no room for them.
    pub(super) fn room_for_notes(&self, more: usize) -> Res<()> {
        if more > 0 && self.song.note_and_point_count().0 + more > MAX_SONG_NOTES {
            return Err(format!("a song holds {MAX_SONG_NOTES} notes in clips"));
        }
        Ok(())
    }

    /// Adds, changes and removes notes of a track's clip in one go, with the overlap rule
    /// (two notes of one pitch never overlap: those named here win). Without a clip there
    /// one is made with `edit.instrument`. A note with a string that is given another pitch
    /// stays there if the fretboard has it there, else it gets another string or none: no
    /// edit is refused for its string.
    pub fn edit_notes(
        &mut self,
        pattern: usize,
        channel: usize,
        edit: &NotesEdit,
    ) -> Res<(NotesEdited, Changes)> {
        self.check_track(pattern, channel)?;
        let ticks = self.pattern_ticks(pattern)?;
        let held = self.clip_ref(pattern, channel).cloned();
        let clip = match (&held, edit.instrument) {
            (Some(clip), Some(n)) if clip.instrument != n => {
                return Err(format!(
                    "the clip plays instrument {} (set_clip gives it another)",
                    clip.instrument
                ))
            }
            (Some(clip), _) => clip.clone(),
            (None, Some(n)) if (1..=SLOT_COUNT).contains(&(n as usize)) => {
                Arc::new(NoteClip::new(n))
            }
            (None, Some(n)) => return Err(format!("instrument {n} does not exist")),
            (None, None) => {
                return Err("there is no clip yet: 'instrument' is needed to make it".to_owned())
            }
        };
        let mut counters = self.counters;
        let board = self.fretboard(channel);
        let after = edited(&clip.notes, edit, board, ticks, &mut counters)?;
        self.room_for_notes(after.notes.len().saturating_sub(clip.notes.len()))?;
        // The same notes with the same ids are no edit.
        let same = held.is_some()
            && after.notes == clip.notes
            && after
                .notes
                .iter()
                .zip(&clip.notes)
                .all(|(a, b)| a.id == b.id);
        let count = after.notes.len();
        let (rev, changes) = self.edit(|d| {
            if same {
                return Ok(clip.rev);
            }
            d.counters = counters;
            Ok(d.put_clip(
                pattern,
                channel,
                Some(NoteClip {
                    notes: after.notes,
                    ..(*clip).clone()
                }),
            ))
        })?;
        Ok((
            NotesEdited {
                ids: after.ids,
                count,
                trimmed: after.trimmed,
                removed: after.removed,
                rev,
            },
            changes,
        ))
    }

    /// Makes an empty clip for an instrument, or gives the clip that is there another one:
    /// the lanes of the pattern that move the old one go along where the new one has the
    /// same (see [`Remap`]). `None` keeps what the clip has, but for one thing: a clip that is
    /// made with 0 of `touch` because its instrument heard no velocities as cells
    /// ([`cells_tell_velocity`](Self::cells_tell_velocity)) gets 1 with one that does.
    pub fn set_clip(
        &mut self,
        pattern: usize,
        channel: usize,
        instrument: Option<u8>,
        touch: Option<f32>,
    ) -> Res<(u64, Remap, Changes)> {
        self.check_track(pattern, channel)?;
        let held = self.clip_ref(pattern, channel).cloned();
        let instrument = instrument
            .or(held.as_ref().map(|c| c.instrument))
            .ok_or("there is no clip yet: 'instrument' is needed to make it")?;
        if !(1..=SLOT_COUNT).contains(&(instrument as usize)) {
            return Err(format!(
                "instrument {instrument} does not exist (1-{SLOT_COUNT})"
            ));
        }
        if let Some(touch) = touch.filter(|t| !(0.0..=1.0).contains(t)) {
            return Err(format!("'touch' {touch} is not 0 to 1"));
        }
        let ((rev, remap), changes) = self.edit(|d| {
            let Some(old) = held else {
                let mut clip = NoteClip::new(instrument);
                clip.touch = touch.unwrap_or(clip.touch);
                return Ok((d.put_clip(pattern, channel, Some(clip)), Remap::default()));
            };
            let touch = touch.unwrap_or_else(|| {
                let learns = old.touch == 0.0
                    && !d.cells_tell_velocity(old.instrument)
                    && d.cells_tell_velocity(instrument);
                if learns {
                    1.0
                } else {
                    old.touch
                }
            });
            if (old.instrument, old.touch) == (instrument, touch) {
                return Ok((old.rev, Remap::default()));
            }
            let clip = NoteClip {
                instrument,
                touch,
                ..(*old).clone()
            };
            let rev = d.put_clip(pattern, channel, Some(clip));
            if old.instrument == instrument {
                return Ok((rev, Remap::default()));
            }
            let remap = d.lanes_follow_clip(pattern, channel, old.instrument, instrument);
            Ok((rev, remap))
        })?;
        Ok((rev, remap, changes))
    }

    /// Whether the cells of a slot tell its patch how hard a note is struck: those of a patch
    /// with a `playing` of its own do, and a drum kit's.
    pub fn cells_tell_velocity(&self, slot: u8) -> bool {
        let sound = (slot as usize).checked_sub(1).and_then(|i| self.sound(i));
        sound.is_some_and(|s| s.playing.is_some() || s.kit.is_some())
    }

    /// How much of a key's velocity the patch of `slot` is to be told when it is played by hand
    /// on a track, so that it sounds as the notes that are there: what the clip of `pattern`
    /// says, or else one of another pattern; for a track of cells as they do it; and all of it
    /// on a track with nothing on it, as a new clip.
    pub fn key_touch(&self, pattern: usize, channel: usize, slot: u8) -> f32 {
        let of = |p: usize| {
            let clip = self.clip_ref(p, channel)?;
            (clip.instrument == slot).then_some(clip.touch)
        };
        let patterns = 0..self.song.patterns.len();
        if let Some(touch) = of(pattern).or_else(|| patterns.clone().find_map(of)) {
            return touch;
        }
        let has_cells = |p: usize| {
            let track = self.song.patterns[p].tracks.get(channel);
            track.is_some_and(|t| t.clip.is_none() && !empty_of_cells(t))
        };
        let untold = !self.cells_tell_velocity(slot) && patterns.into_iter().any(has_cells);
        !untold as u8 as f32
    }

    /// Takes a track's clip away. Returns how many notes it had.
    pub fn clear_clip(&mut self, pattern: usize, channel: usize) -> Res<(usize, Changes)> {
        self.check_track(pattern, channel)?;
        let track = self.song.patterns[pattern].tracks.get(channel);
        let there = track.is_some_and(|t| t.clip.is_some() || t.kept_clip().is_some());
        let removed = self.clip_ref(pattern, channel).map_or(0, |c| c.notes.len());
        let ((), changes) = self.edit(|d| {
            if there {
                d.put_clip(pattern, channel, None);
            }
            Ok(())
        })?;
        Ok((removed, changes))
    }

    // ----- as operations ------------------------------------------------------------------

    pub(super) fn op_edit_notes(&mut self, op: &Value) -> Res<Value> {
        fields::only(
            op,
            &["pattern", "channel", "instrument", "add", "set", "remove"],
        )?;
        let (pattern, channel) = (fields::index(op, "pattern")?, fields::index(op, "channel")?);
        let add = fields::list(op, "add")?;
        if add.len() > MAX_CLIP_NOTES {
            return Err(format!("a clip holds {MAX_CLIP_NOTES} notes"));
        }
        let each = |i: usize, key: &str, e: String| format!("note {i} of '{key}': {e}");
        let edit = NotesEdit {
            instrument: fields::opt_slot(op)?,
            add: add
                .iter()
                .enumerate()
                .map(|(i, v)| note_to_add(v).map_err(|e| each(i, "add", e)))
                .collect::<Res<_>>()?,
            set: fields::list(op, "set")?
                .iter()
                .enumerate()
                .map(|(i, v)| note_to_set(v).map_err(|e| each(i, "set", e)))
                .collect::<Res<_>>()?,
            remove: fields::ids(op, "remove")?,
        };
        let (done, changes) = self.edit_notes(pattern, channel, &edit)?;
        Ok(done.to_json(pattern, channel, &changes))
    }

    pub(super) fn op_set_clip(&mut self, op: &Value) -> Res<Value> {
        fields::only(op, &["pattern", "channel", "instrument", "touch"])?;
        let (pattern, channel) = (fields::index(op, "pattern")?, fields::index(op, "channel")?);
        let instrument = fields::opt_slot(op)?;
        let touch = fields::opt_number(op, "touch", 0.0, 1.0)?;
        if (instrument, touch) == (None, None) {
            return Err("'instrument' (the slot number, 1-130) or 'touch' is needed".to_owned());
        }
        let (rev, remap, changes) = self.set_clip(pattern, channel, instrument, touch)?;
        let mut v = json!({
            "clip": {"pattern": pattern, "channel": channel, "rev": rev},
            "changed": changes.to_json(),
        });
        remap.add_to(&mut v);
        Ok(v)
    }

    pub(super) fn op_clear_clip(&mut self, op: &Value) -> Res<Value> {
        fields::only(op, &["pattern", "channel"])?;
        let (removed, changes) =
            self.clear_clip(fields::index(op, "pattern")?, fields::index(op, "channel")?)?;
        Ok(json!({"removed": removed, "changed": changes.to_json()}))
    }

    /// `transform_notes`: a command on the notes named by `ids`, or that start in
    /// `[tick0, tick1)`, or all.
    pub(super) fn op_transform_notes(&mut self, op: &Value) -> Res<Value> {
        let action = crate::edit::json::req_str(op, "action")?;
        let own: &[&str] = match action {
            "move" => &["ticks", "pitch"],
            "length" => &["add", "factor", "set"],
            "velocity" => &["add", "factor", "set", "from", "to"],
            "quantise" | "quantize" => &["grid", "strength", "swing", "what"],
            "legato" | "join" => &[],
            "duplicate" => &["ticks", "copies"],
            "stretch" => &["factor", "origin"],
            "split" => &["tick", "reach"],
            "mute" => &["on"],
            other => {
                return Err(format!(
                    "'{other}' is no action (move, length, velocity, quantise, legato, duplicate, stretch, split, join, mute)"
                ))
            }
        };
        let mut known = vec!["pattern", "channel", "action", "ids", "tick0", "tick1"];
        known.extend(own);
        fields::only(op, &known)?;
        let (pattern, channel) = (fields::index(op, "pattern")?, fields::index(op, "channel")?);
        self.check_track(pattern, channel)?;
        let ticks = self.pattern_ticks(pattern)?;
        let clip = self
            .clip_ref(pattern, channel)
            .cloned()
            .ok_or("there is no clip on this track")?;

        let most = (MAX_PATTERN_ROWS * TICKS_PER_ROW) as i64;
        let chosen: Vec<_> = if op.get("ids").is_some_and(|v| !v.is_null()) {
            let ids: HashSet<u32> = fields::ids(op, "ids")?.into_iter().collect();
            let chosen: Vec<_> = clip
                .notes
                .iter()
                .filter(|n| ids.contains(&n.id))
                .copied()
                .collect();
            if chosen.len() < ids.len() {
                let there: HashSet<u32> = chosen.iter().map(|n| n.id).collect();
                let missing = ids.iter().filter(|id| !there.contains(id)).min();
                return Err(format!(
                    "the clip has no note {}",
                    missing.copied().unwrap_or(0)
                ));
            }
            chosen
        } else {
            let from = fields::opt_whole(op, "tick0", 0, most)?.unwrap_or(0);
            let to = fields::opt_whole(op, "tick1", 0, most)?.unwrap_or(most);
            clip.notes
                .iter()
                .filter(|n| (from..to).contains(&(n.tick as i64)))
                .copied()
                .collect()
        };

        let amount = || -> Res<Amount> {
            let given = Amount {
                set: fields::opt_float(op, "set")?,
                factor: fields::opt_float(op, "factor")?.unwrap_or(1.0),
                add: fields::opt_float(op, "add")?.unwrap_or(0.0),
            };
            if ["set", "factor", "add"].iter().all(|k| op.get(k).is_none()) {
                return Err(format!("{action} needs 'add', 'factor' or 'set'"));
            }
            Ok(given)
        };
        let transform = match action {
            "move" => Transform::Move {
                ticks: fields::opt_whole(op, "ticks", -most, most)?.unwrap_or(0),
                pitch: fields::opt_whole(op, "pitch", -127, 127)?.unwrap_or(0),
            },
            "length" => Transform::Length(amount()?),
            "velocity" => match (fields::opt_float(op, "from")?, fields::opt_float(op, "to")?) {
                (Some(from), Some(to)) => Transform::VelocityRamp { from, to },
                (None, None) => Transform::Velocity(amount()?),
                _ => return Err("a velocity ramp needs 'from' and 'to'".to_owned()),
            },
            "quantise" | "quantize" => {
                let (start, end) = match crate::edit::json::opt_str(op, "what")? {
                    None | Some("start") => (true, false),
                    Some("end") => (false, true),
                    Some("both") => (true, true),
                    Some(other) => {
                        return Err(format!("'{other}' cannot be quantised (start, end, both)"))
                    }
                };
                Transform::Quantise {
                    grid: fields::req_whole(op, "grid", 1, most)? as u32,
                    strength: fields::opt_number(op, "strength", 0.0, 1.0)?.unwrap_or(1.0) as f64,
                    swing: fields::opt_number(op, "swing", 0.0, 1.0)?.unwrap_or(0.0) as f64,
                    start,
                    end,
                }
            }
            "legato" => Transform::Legato,
            "join" => Transform::Join,
            "duplicate" => Transform::Duplicate {
                ticks: fields::req_whole(op, "ticks", -most, most)?,
                copies: fields::opt_whole(op, "copies", 1, MAX_CLIP_NOTES as i64)?.unwrap_or(1)
                    as u32,
            },
            "stretch" => {
                let factor =
                    fields::opt_float(op, "factor")?.ok_or("'factor' is needed (a number)")?;
                if !(0.0..=1000.0).contains(&factor) || factor == 0.0 {
                    return Err(format!(
                        "a stretch of {factor} is not above 0 and up to 1000"
                    ));
                }
                Transform::Stretch {
                    factor,
                    origin: fields::opt_whole(op, "origin", 0, most)?,
                }
            }
            "split" => Transform::Split {
                tick: fields::req_whole(op, "tick", 0, most)? as u32,
                reach: match op.get("reach") {
                    None => Reach::Struck,
                    // (By the words of a note's `play`.)
                    Some(v) => {
                        let mut play = Play::default();
                        play.change(&json!({ "reach": v }))?;
                        play.reach
                    }
                },
            },
            _ => Transform::Mute {
                on: fields::opt_switch(op, "on")?,
            },
        };
        let edit = transform.edit(&chosen, ticks)?;
        let copies = matches!(transform, Transform::Duplicate { .. });
        let (mut done, changes) = self.edit_notes(pattern, channel, &edit)?;
        // The notes worked on, as they are now.
        let named: HashSet<u32> = chosen
            .iter()
            .filter(|_| !copies)
            .map(|n| n.id)
            .chain(done.ids.iter().copied())
            .collect();
        done.ids = self.clip_ref(pattern, channel).map_or_else(Vec::new, |c| {
            c.notes
                .iter()
                .map(|n| n.id)
                .filter(|id| named.contains(id))
                .collect()
        });
        Ok(done.to_json(pattern, channel, &changes))
    }

    /// Whether a track of a pattern holds neither cells nor a clip.
    pub(super) fn track_is_empty(&self, pattern: usize, channel: usize) -> bool {
        self.song.patterns[pattern]
            .tracks
            .get(channel)
            .is_none_or(|t| t.clip.is_none() && t.kept_clip().is_none() && empty_of_cells(t))
    }
}
