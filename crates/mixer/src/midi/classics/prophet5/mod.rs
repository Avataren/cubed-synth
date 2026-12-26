//! The Sequential Circuits Prophet-5, a polyphonic synthesizer of 1978. A voice is its panel, the
//! knobs in the steps the instrument stores ([`panel`]); the node that plays it is `polymod`.

mod panel;
mod reader;
mod table;
#[cfg(test)]
mod tests;

use serde_json::{json, Map, Value};

use super::super::presets::PresetSource;
use super::{bytes, Classic};
use panel::Panel;

pub(super) const PROPHET5: Classic = Classic {
    source: PresetSource::Prophet5,
    ready: true,
    tags: &["prophet", "sequential", "analog", "synth"],
    patches: include_str!("patches.json"),
    sounds: include_str!("sounds.json"),
    rows: table::SOUNDS,
    kits: table::KITS,
    program,
    read: reader::read,
};

/// How loud the programs are. The maker's own are far apart: with this gain the middle one of the
/// forty of 1978 is 3 dB softer than the DX7's voices and the middle one of the 160 of 2020, whose
/// mixers are turned up further, 4 dB louder.
const GAIN: f64 = 0.8;

/// A program: an object of settings, or the 24 bytes of the original's memory in hexadecimal.
fn program(voice: &Value) -> Result<Map<String, Value>, String> {
    let panel = match voice {
        Value::String(_) => reader::original(&bytes(voice)?)?,
        _ => Panel::from_json(voice)?,
    };
    let node = |(key, value): (&str, Value)| json!(["Prophet", key, value]);
    let set: Vec<Value> = panel.settings().into_iter().map(node).collect();
    let mut entry = Map::new();
    entry.insert("patch".into(), json!("prophet"));
    entry.insert("set".into(), json!(set));
    entry.insert("gain".into(), json!(GAIN));
    // The wheel does what the panel says and no vibrato of the synth's own.
    entry.insert("vibrato".into(), json!({ "wheel": 0 }));
    // The first ones do not feel how hard a key is struck, but a song without any of it would
    // be hard to listen to.
    let touch = if panel.touches_volume() { 1.0 } else { 0.5 };
    entry.insert("dynamics".into(), json!(touch));
    if panel.is_unison() {
        entry.insert("mono".into(), json!(true));
        entry.insert("legato".into(), json!(panel.is_legato()));
        if let Some(seconds) = panel.glide() {
            entry.insert("glide".into(), json!(seconds));
        }
    }
    Ok(entry)
}
