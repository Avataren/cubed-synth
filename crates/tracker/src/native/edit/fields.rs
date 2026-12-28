//! Reading the fields of the operations on clips, lanes and the mix.
//!
//! These say which fields they know: one they do not is refused by its name, since a
//! misspelt `velocity` that is dropped looks like a note that would not change. A whole
//! number may be written as a float (a script's numbers are), and an empty list may arrive
//! as an empty object (a script's empty table is both).

use serde_json::{Map, Value};

use crate::edit::json::{field, Res};
use crate::native::clip::{brief, Note, Target, MAX_NOTE_LEN, MAX_TICK, MAX_VOLUME};
use crate::native::{Play, SLOT_COUNT};

/// The most characters of a label.
const MAX_LABEL: usize = 80;

/// The fields every operation has.
const COMMON: [&str; 3] = ["op", "group", "label"];

/// Refuses a field that is not in `known`.
pub(super) fn only(op: &Value, known: &[&str]) -> Res<()> {
    let name = op.get("op").and_then(Value::as_str).unwrap_or("the edit");
    let Some(map) = op.as_object() else {
        return Err("an operation is an object".to_owned());
    };
    match map
        .keys()
        .find(|k| !COMMON.contains(&k.as_str()) && !known.contains(&k.as_str()))
    {
        None => Ok(()),
        Some(key) => Err(format!(
            "{name} has no field '{key}' (it takes {})",
            known.join(", ")
        )),
    }
}

/// The same for an object inside an operation.
pub(super) fn only_of(what: &str, map: &Map<String, Value>, known: &[&str]) -> Res<()> {
    match map.keys().find(|k| !known.contains(&k.as_str())) {
        None => Ok(()),
        Some(key) => Err(format!(
            "{what} has no field '{key}' (it takes {})",
            known.join(", ")
        )),
    }
}

/// A number with what it counts: `1 note`, `2 notes`.
pub(super) fn counted(n: usize, what: &str) -> String {
    format!("{n} {what}{}", if n == 1 { "" } else { "s" })
}

/// A label as a step keeps it.
pub(super) fn label_text(label: &str) -> Res<String> {
    let label = label.trim();
    if label.is_empty() || label.chars().count() > MAX_LABEL {
        return Err(format!("a label has 1 to {MAX_LABEL} characters"));
    }
    Ok(label.to_owned())
}

/// A whole number `min` to `max`.
pub(super) fn whole_of(what: &str, v: &Value, min: i64, max: i64) -> Res<i64> {
    match v.as_f64() {
        Some(x) if x.fract() == 0.0 && (min as f64..=max as f64).contains(&x) => Ok(x as i64),
        Some(x) if x.fract() == 0.0 => Err(format!("{what} {x} is not {min} to {max}")),
        _ => Err(format!("{what} must be a whole number, not {}", brief(v))),
    }
}

pub(super) fn opt_whole(op: &Value, key: &str, min: i64, max: i64) -> Res<Option<i64>> {
    field(op, key)
        .map(|v| whole_of(&format!("'{key}'"), v, min, max))
        .transpose()
}

pub(super) fn req_whole(op: &Value, key: &str, min: i64, max: i64) -> Res<i64> {
    opt_whole(op, key, min, max)?.ok_or_else(|| format!("'{key}' is needed (a whole number)"))
}

/// A place in a list (a pattern, a track): its existence is checked where it is used.
pub(super) fn index(op: &Value, key: &str) -> Res<usize> {
    Ok(req_whole(op, key, 0, u32::MAX as i64)? as usize)
}

pub(super) fn opt_index(op: &Value, key: &str) -> Res<Option<usize>> {
    Ok(opt_whole(op, key, 0, u32::MAX as i64)?.map(|v| v as usize))
}

pub(super) fn opt_slot(op: &Value) -> Res<Option<u8>> {
    Ok(opt_whole(op, "instrument", 1, SLOT_COUNT as i64)?.map(|v| v as u8))
}

/// A number `min` to `max`, as the `f32` it is held as (never -0).
pub(super) fn number_of(what: &str, v: &Value, min: f32, max: f32) -> Res<f32> {
    let Some(x) = v.as_f64() else {
        return Err(format!("{what} must be a number, not {}", brief(v)));
    };
    let held = x as f32;
    if held.is_finite() && (min..=max).contains(&held) {
        Ok(held + 0.0)
    } else {
        Err(format!("{what} {x} is not {min} to {max}"))
    }
}

pub(super) fn opt_number(op: &Value, key: &str, min: f32, max: f32) -> Res<Option<f32>> {
    field(op, key)
        .map(|v| number_of(&format!("'{key}'"), v, min, max))
        .transpose()
}

pub(super) fn opt_float(op: &Value, key: &str) -> Res<Option<f64>> {
    match field(op, key) {
        None => Ok(None),
        Some(v) => v
            .as_f64()
            .filter(|x| x.is_finite())
            .map(Some)
            .ok_or_else(|| format!("'{key}' must be a number, not {}", brief(v))),
    }
}

/// A switch: true or false, or 1 and 0 (as a flat read has them).
pub(super) fn switch_of(what: &str, v: &Value) -> Res<bool> {
    match (v.as_bool(), v.as_f64()) {
        (Some(on), _) => Ok(on),
        (_, Some(x)) if x == 0.0 || x == 1.0 => Ok(x == 1.0),
        _ => Err(format!("{what} must be true or false, not {}", brief(v))),
    }
}

pub(super) fn opt_switch(op: &Value, key: &str) -> Res<Option<bool>> {
    field(op, key)
        .map(|v| switch_of(&format!("'{key}'"), v))
        .transpose()
}

/// A list field; none and an empty object are an empty list.
pub(super) fn list<'a>(op: &'a Value, key: &str) -> Res<&'a [Value]> {
    match field(op, key) {
        None => Ok(&[]),
        Some(Value::Array(list)) => Ok(list),
        Some(Value::Object(map)) if map.is_empty() => Ok(&[]),
        Some(v) => Err(format!("'{key}' must be a list, not {}", brief(v))),
    }
}

/// A list of ids.
pub(super) fn ids(op: &Value, key: &str) -> Res<Vec<u32>> {
    list(op, key)?
        .iter()
        .map(|v| Ok(whole_of(&format!("an id in '{key}'"), v, 0, u32::MAX as i64)? as u32))
        .collect()
}

/// The target field of a lane operation.
pub(super) fn target(op: &Value) -> Res<Target> {
    let text = crate::edit::json::req_str(op, "target")?;
    Target::parse(text).ok_or_else(|| {
        format!(
            "'{text}' is no target (volume, pan, pitch, macro1 to macro4, reverb, chorus, or instrument/node/parameter)"
        )
    })
}

/// What an edit does to how a note is played.
#[derive(Clone, Debug, PartialEq)]
pub enum PlaySet {
    /// It is played so, however it was.
    To(Play),
    /// What an object names changes, the rest stays: see [`Play::change`].
    Part(Value),
}

impl PlaySet {
    /// Whether it says which string, or that there is none.
    pub(super) fn names_string(&self) -> bool {
        match self {
            PlaySet::To(_) => true,
            PlaySet::Part(with) => with.get("string").is_some(),
        }
    }

    pub(super) fn put(&self, play: &mut Play) -> Res<()> {
        match self {
            PlaySet::To(p) => *play = *p,
            PlaySet::Part(with) => play.change(with)?,
        }
        Ok(())
    }
}

/// The changes of one note: a field that is none stays as it is.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NoteSet {
    pub id: u32,
    pub tick: Option<u16>,
    pub len: Option<u16>,
    pub pitch: Option<u8>,
    pub vel: Option<u8>,
    pub mute: Option<bool>,
    pub play: Option<PlaySet>,
}

/// The places of a note's fields when it is a list.
const NOTE_FIELDS: [&str; 5] = ["tick", "len", "pitch", "vel", "mute"];

fn note_field(set: &mut NoteSet, key: &str, v: &Value) -> Res<()> {
    match key {
        "tick" => set.tick = Some(whole_of(key, v, 0, MAX_TICK as i64)? as u16),
        "len" => set.len = Some(whole_of(key, v, 1, MAX_NOTE_LEN as i64)? as u16),
        "pitch" => set.pitch = Some(whole_of(key, v, 0, 127)? as u8),
        "vel" => set.vel = Some(whole_of(key, v, 1, 127)? as u8),
        "mute" => set.mute = Some(switch_of(key, v)?),
        "play" => {
            // (Nothing takes all of it away.)
            set.play = Some(match v {
                Value::Null | Value::Bool(false) => PlaySet::To(Play::default()),
                v => PlaySet::Part(v.clone()),
            });
        }
        "id" => set.id = whole_of(key, v, 0, u32::MAX as i64)? as u32,
        other => {
            return Err(format!(
                "a note has no field '{other}' (id, {}, play)",
                NOTE_FIELDS.join(", ")
            ))
        }
    }
    Ok(())
}

/// A note to add: `{tick, len, pitch, vel, mute, play}` by name, or in this order without
/// `play` as a list.
pub(super) fn note_to_add(v: &Value) -> Res<Note> {
    let mut set = NoteSet::default();
    match v {
        Value::Object(map) => {
            for (key, v) in map {
                if key == "id" {
                    return Err("a note to add has no id yet".to_owned());
                }
                note_field(&mut set, key, v)?;
            }
        }
        Value::Array(list) if (3..=5).contains(&list.len()) => {
            for (key, v) in NOTE_FIELDS.iter().zip(list) {
                note_field(&mut set, key, v)?;
            }
        }
        v => {
            return Err(format!(
                "{} is no note ({{tick, len, pitch, vel, mute, play}})",
                brief(v)
            ))
        }
    }
    let missing = |key: &str| format!("it has no {key}");
    let mut play = Play::default();
    if let Some(set) = &set.play {
        set.put(&mut play)?;
    }
    Ok(Note {
        tick: set.tick.ok_or_else(|| missing("tick"))?,
        len: set.len.ok_or_else(|| missing("len"))?,
        pitch: set.pitch.ok_or_else(|| missing("pitch"))?,
        vel: set.vel.unwrap_or(100),
        mute: set.mute.unwrap_or(false),
        id: 0,
        play,
    })
}

/// A note to change: `{id, ..}` with the fields that change.
pub(super) fn note_to_set(v: &Value) -> Res<NoteSet> {
    let map = v
        .as_object()
        .ok_or_else(|| format!("{} is no note to change ({{id, ..}})", brief(v)))?;
    let mut set = NoteSet::default();
    for (key, v) in map {
        note_field(&mut set, key, v)?;
    }
    if set.id == 0 {
        return Err("it has no id".to_owned());
    }
    Ok(set)
}

/// The changes of one point.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PointSet {
    /// 0 for one to add.
    pub id: u32,
    pub tick: Option<u16>,
    /// In the target's unit. (An option may be given by its name: it is looked up where the
    /// target is known.)
    pub value: Option<Value>,
    pub hold: Option<bool>,
    pub curve: Option<f32>,
}

fn point_shape(set: &mut PointSet, key: &str, v: &Value) -> Res<()> {
    match v.as_str() {
        Some("hold") => set.hold = Some(true),
        Some("line" | "linear") => set.hold = Some(false),
        Some(other) => return Err(format!("{key} '{other}' is not hold or line")),
        None => set.curve = Some(number_of("curve", v, -1.0, 1.0)?),
    }
    Ok(())
}

fn point_field(set: &mut PointSet, key: &str, v: &Value) -> Res<()> {
    match key {
        "tick" => set.tick = Some(whole_of(key, v, 0, MAX_TICK as i64)? as u16),
        "value" => set.value = Some(v.clone()),
        "hold" => set.hold = Some(switch_of(key, v)?),
        "curve" | "shape" => point_shape(set, key, v)?,
        "id" => set.id = whole_of(key, v, 0, u32::MAX as i64)? as u32,
        other => {
            return Err(format!(
                "a point has no field '{other}' (id, tick, value, hold, curve, shape)"
            ))
        }
    }
    Ok(())
}

/// A point to add: `{tick, value, hold, curve}` by name, or `{tick, value, "hold" | curve}`.
pub(super) fn point_to_add(v: &Value) -> Res<PointSet> {
    let mut set = PointSet::default();
    match v {
        Value::Object(map) => {
            for (key, v) in map {
                if key == "id" {
                    return Err("a point to add has no id yet".to_owned());
                }
                point_field(&mut set, key, v)?;
            }
        }
        Value::Array(list) if (2..=3).contains(&list.len()) => {
            for (key, v) in ["tick", "value", "curve"].iter().zip(list) {
                point_field(&mut set, key, v)?;
            }
        }
        v => {
            return Err(format!(
                "{} is no point ({{tick, value, \"hold\" or a curve}})",
                brief(v)
            ))
        }
    }
    if set.tick.is_none() {
        return Err("it has no tick".to_owned());
    }
    if set.value.is_none() {
        return Err("it has no value".to_owned());
    }
    Ok(set)
}

pub(super) fn point_to_set(v: &Value) -> Res<PointSet> {
    let map = v
        .as_object()
        .ok_or_else(|| format!("{} is no point to change ({{id, ..}})", brief(v)))?;
    let mut set = PointSet::default();
    for (key, v) in map {
        point_field(&mut set, key, v)?;
    }
    if set.id == 0 {
        return Err("it has no id".to_owned());
    }
    Ok(set)
}

/// The fields of a strip with their ranges.
pub(super) const STRIP_FIELDS: [(&str, f32, f32); 4] = [
    ("volume", 0.0, MAX_VOLUME),
    ("pan", -1.0, 1.0),
    ("reverb", 0.0, 1.0),
    ("chorus", 0.0, 1.0),
];
