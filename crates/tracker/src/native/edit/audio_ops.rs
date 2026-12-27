//! The operations on recorded sound as JSON.

use serde_json::{json, Value};

use super::audio::{AudioEdit, AudioSet};
use super::fields::{self, number_of, only_of, switch_of, whole_of};
use super::{Changes, NativeDoc};
use crate::edit::json::{field, req_str, Res};
use crate::native::audio::{MAX_CLIP_GAIN, MAX_RECORDING_SECONDS};
use crate::native::clip::{brief, MAX_TICK};
use crate::native::{Recording, Take, MAX_TRACKS, SLOT_COUNT};
use cubed_dsp::wav;

const CLIP_FIELDS: [&str; 13] = [
    "channel",
    "order",
    "tick",
    "seconds",
    "recording",
    "from",
    "takes",
    "take",
    "gain",
    "fade_in",
    "fade_out",
    "mute",
    "name",
];

fn seconds_of(what: &str, v: &Value) -> Res<f64> {
    match v.as_f64() {
        Some(x) if (0.0..=MAX_RECORDING_SECONDS).contains(&x) => Ok(x + 0.0),
        Some(x) => Err(format!("{what} {x} is not 0 to {MAX_RECORDING_SECONDS}")),
        None => Err(format!("{what} must be a number, not {}", brief(v))),
    }
}

fn text_of(what: &str, v: &Value) -> Res<String> {
    let text = v.as_str().map(str::to_owned);
    text.ok_or_else(|| format!("{what} must be text, not {}", brief(v)))
}

/// A take: `{recording, from}`, or the two in a list as the file has them.
fn take_of(v: &Value) -> Res<Take> {
    let (recording, from) = match v {
        Value::Object(map) => {
            only_of("a take", map, &["recording", "from"])?;
            (map.get("recording"), map.get("from"))
        }
        Value::Array(list) if (1..=2).contains(&list.len()) => (list.first(), list.get(1)),
        v => return Err(format!("{} is no take ({{recording, from}})", brief(v))),
    };
    Ok(Take {
        recording: text_of("'recording'", recording.unwrap_or(&Value::Null))?,
        from: from.map_or(Ok(0.0), |v| seconds_of("'from'", v))?,
    })
}

/// A clip to add, or (`id`) the changes of one.
fn clip_of(v: &Value, id: bool) -> Res<AudioSet> {
    let map = v
        .as_object()
        .ok_or_else(|| format!("{} is no clip ({{channel, order, tick, ..}})", brief(v)))?;
    let mut set = AudioSet::default();
    for (key, v) in map {
        let what = format!("'{key}'");
        match key.as_str() {
            "id" if id => set.id = whole_of(&what, v, 0, u32::MAX as i64)? as u32,
            "channel" => {
                set.channel = Some(whole_of(&what, v, 0, MAX_TRACKS as i64 - 1)? as usize);
            }
            "order" => set.order = Some(whole_of(&what, v, 0, u16::MAX as i64)? as usize),
            "tick" => set.tick = Some(whole_of(&what, v, 0, MAX_TICK as i64)? as u32),
            "seconds" => set.seconds = Some(seconds_of(&what, v)?),
            "recording" => set.recording = Some(text_of(&what, v)?),
            "from" => set.from = Some(seconds_of(&what, v)?),
            "takes" => {
                let takes = v.as_array();
                let takes = takes
                    .ok_or_else(|| format!("{what} must be a list"))?
                    .iter();
                set.takes = Some(takes.map(take_of).collect::<Res<_>>()?);
            }
            "take" => set.take = Some(whole_of(&what, v, 0, u16::MAX as i64)? as usize),
            "gain" => set.gain = Some(number_of(&what, v, 0.0, MAX_CLIP_GAIN)?),
            "fade_in" => set.fade_in = Some(seconds_of(&what, v)?),
            "fade_out" => set.fade_out = Some(seconds_of(&what, v)?),
            "mute" => set.mute = Some(switch_of(&what, v)?),
            "name" if v.is_null() => set.name = Some(String::new()),
            "name" => set.name = Some(text_of(&what, v)?),
            _ => {
                return Err(format!(
                    "a clip has no field '{key}' (it has {})",
                    CLIP_FIELDS.join(", ")
                ))
            }
        }
    }
    if id && set.id == 0 {
        return Err("it has no id".to_owned());
    }
    Ok(set)
}

/// A list of clips, each error with its place in it.
fn clips_of(op: &Value, key: &str, id: bool) -> Res<Vec<AudioSet>> {
    let clips = fields::list(op, key)?.iter().enumerate();
    clips
        .map(|(i, v)| clip_of(v, id).map_err(|e| format!("clip {i} of '{key}': {e}")))
        .collect()
}

fn with(mut v: Value, changes: &Changes) -> Res<Value> {
    v["changed"] = changes.to_json();
    Ok(v)
}

/// The place an edge or a cut goes to.
fn place(op: &Value) -> Res<(usize, u32)> {
    let order = fields::index(op, "order")?;
    // (The end of the longest pattern is a place too.)
    let tick = fields::req_whole(op, "tick", 0, MAX_TICK as i64 + 1)?;
    Ok((order, tick as u32))
}

impl NativeDoc {
    pub(super) fn op_set_audio_track(&mut self, op: &Value) -> Res<Value> {
        fields::only(op, &["channel", "instrument"])?;
        let channel = fields::index(op, "channel")?;
        let slot = fields::opt_whole(op, "instrument", 1, SLOT_COUNT as i64)?;
        with(
            json!({}),
            &self.set_audio_track(channel, slot.map(|n| n as u8))?,
        )
    }

    pub(super) fn op_add_recording(&mut self, op: &Value) -> Res<Value> {
        fields::only(op, &["name", "data", "rate"])?;
        let name = field(op, "name").map_or(Ok(String::new()), |v| text_of("'name'", v))?;
        let rate = fields::opt_float(op, "rate")?;
        let sound = wav::decode_wav(&wav::base64_decode(req_str(op, "data")?)?)?;
        let channels = u8::try_from(sound.channels).unwrap_or(u8::MAX);
        let rate = rate.unwrap_or(sound.rate as f64);
        let recording = Recording::from_frames(&name, &sound.samples, channels, rate)?;
        let seconds = recording.seconds();
        let (id, changes) = self.add_recording(recording)?;
        with(json!({"recording": id, "seconds": seconds}), &changes)
    }

    pub(super) fn op_rename_recording(&mut self, op: &Value) -> Res<Value> {
        fields::only(op, &["recording", "name"])?;
        let changes = self.rename_recording(req_str(op, "recording")?, req_str(op, "name")?)?;
        with(json!({}), &changes)
    }

    pub(super) fn op_drop_recordings(&mut self, op: &Value) -> Res<Value> {
        fields::only(op, &[])?;
        let (dropped, changes) = self.drop_recordings()?;
        with(json!({"dropped": dropped}), &changes)
    }

    pub(super) fn op_edit_audio(&mut self, op: &Value) -> Res<Value> {
        fields::only(op, &["add", "set", "remove", "cut"])?;
        let edit = AudioEdit {
            add: clips_of(op, "add", false)?,
            set: clips_of(op, "set", true)?,
            remove: fields::ids(op, "remove")?,
            cut: fields::opt_switch(op, "cut")?.unwrap_or(false),
        };
        let (ids, changes) = self.edit_audio(&edit)?;
        with(json!({"ids": ids}), &changes)
    }

    pub(super) fn op_move_audio(&mut self, op: &Value) -> Res<Value> {
        fields::only(op, &["ids", "ticks", "channels", "copy", "cut"])?;
        let far = u32::MAX as i64;
        let ((ids, ticks), changes) = self.move_audio(
            &fields::ids(op, "ids")?,
            fields::opt_whole(op, "ticks", -far, far)?.unwrap_or(0),
            fields::opt_whole(op, "channels", -32, 32)?.unwrap_or(0) as i32,
            fields::opt_switch(op, "copy")?.unwrap_or(false),
            fields::opt_switch(op, "cut")?.unwrap_or(false),
        )?;
        with(json!({"ids": ids, "ticks": ticks}), &changes)
    }

    pub(super) fn op_trim_audio(&mut self, op: &Value) -> Res<Value> {
        fields::only(op, &["id", "edge", "order", "tick"])?;
        let id = fields::req_whole(op, "id", 0, u32::MAX as i64)? as u32;
        let start = match req_str(op, "edge")? {
            "start" => true,
            "end" => false,
            other => return Err(format!("'{other}' is no edge (start, end)")),
        };
        let (order, tick) = place(op)?;
        let (clip, changes) = self.trim_audio(id, start, order, tick)?;
        let now = json!({"order": clip.order, "tick": clip.tick, "seconds": clip.seconds});
        with(now, &changes)
    }

    pub(super) fn op_split_audio(&mut self, op: &Value) -> Res<Value> {
        fields::only(op, &["ids", "order", "tick"])?;
        let (order, tick) = place(op)?;
        let ((left, right), changes) = self.split_audio(&fields::ids(op, "ids")?, order, tick)?;
        with(json!({"left": left, "right": right}), &changes)
    }

    pub(super) fn op_join_audio(&mut self, op: &Value) -> Res<Value> {
        fields::only(op, &["ids"])?;
        let (id, changes) = self.join_audio(&fields::ids(op, "ids")?)?;
        with(json!({"id": id}), &changes)
    }
}
