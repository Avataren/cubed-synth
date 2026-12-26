//! The Roland Juno-106, a polyphonic synthesizer of 1984. A voice is its 18 bytes in hexadecimal
//! ([`reader`] says what they are); the nodes that play it are `dco_voice` and `bbd_chorus`.

mod reader;
mod table;
#[cfg(test)]
mod tests;

use serde_json::{json, Map, Value};

use super::super::presets::PresetSource;
use super::{bytes, Classic};

pub(super) const JUNO106: Classic = Classic {
    source: PresetSource::Juno106,
    ready: true,
    tags: &["juno", "106", "roland", "analog", "synth"],
    patches: include_str!("patches.json"),
    sounds: include_str!("sounds.json"),
    rows: table::SOUNDS,
    kits: table::KITS,
    program,
    read: reader::read,
};

/// How much louder the patch is than its program (`examples/classics/juno106.rs`).
const INSIDE: f64 = 8.0;
/// The gain that puts the middle one of the instrument's own patches where the DX7's voices are.
const GAIN: f64 = 0.7;

/// A patch as a program: the sliders, six voices, and half of General MIDI's touch. (The
/// instrument has none; a song without any would be hard to listen to.)
fn program(voice: &Value) -> Result<Map<String, Value>, String> {
    let (settings, chorus) = reader::settings(&bytes(voice)?)?;
    let mut set: Vec<Value> = settings
        .into_iter()
        .map(|(key, value)| json!(["Juno-106", key, value]))
        .collect();
    set.push(match chorus {
        Some(mode) => json!(["bbd_chorus", "mode", mode]),
        None => json!(["bbd_chorus", "active", false]),
    });
    let mut entry = Map::new();
    entry.insert("patch".into(), json!("juno"));
    entry.insert("set".into(), json!(set));
    entry.insert("polyphony".into(), json!(6));
    entry.insert("dynamics".into(), json!(0.5));
    entry.insert("gain".into(), json!(GAIN / INSIDE));
    Ok(entry)
}
