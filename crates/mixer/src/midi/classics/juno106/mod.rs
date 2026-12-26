//! The Roland Juno-106, a polyphonic synthesizer of 1984. A voice is its 18 bytes in hexadecimal
//! ([`reader`] says what they are); the nodes that play it are `dco_voice` and `bbd_chorus`.
//!
//! The instrument can play all its six voices on one key. That is a way to use the keyboard and
//! not stored with a patch: `{"patch": "..", "unison": true}` is a voice that is played so.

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

/// How many voices the instrument has.
const VOICES: usize = 6;
/// How much softer each of them is when all play one key, so that a patch is about as loud as with
/// one. Six oscillators add up to 8 dB more, and the noise, which is one source for all, to 16:
/// 10 to 14 with the four patches that Roland's list wants played so.
const TOGETHER: f64 = 0.25;

/// A patch as a program: the sliders, six voices, and half of General MIDI's touch. (The
/// instrument has none; a song without any would be hard to listen to.)
fn program(voice: &Value) -> Result<Map<String, Value>, String> {
    let (patch, unison) = match voice {
        Value::Object(said) => {
            let known = |key: &String| key == "patch" || key == "unison";
            if let Some(key) = said.keys().find(|key| !known(key)) {
                return Err(format!("a voice has no '{key}'"));
            }
            (&voice["patch"], voice["unison"] == json!(true))
        }
        _ => (voice, false),
    };
    let (settings, chorus) = reader::settings(&bytes(patch)?)?;
    // In unison each voice is a node of its own.
    let nodes: Vec<String> = match unison {
        false => vec!["Juno-106".into()],
        true => (1..=VOICES).map(|n| format!("Juno-106 {n}")).collect(),
    };
    let mut set: Vec<Value> = Vec::new();
    for node in &nodes {
        let sliders = settings.iter();
        set.extend(sliders.map(|(key, value)| json!([node, key, value])));
    }
    set.push(match chorus {
        Some(mode) => json!(["bbd_chorus", "mode", mode]),
        None => json!(["bbd_chorus", "active", false]),
    });
    let mut entry = Map::new();
    entry.insert("set".into(), json!(set));
    let mut gain = GAIN / INSIDE;
    if unison {
        gain *= TOGETHER;
        entry.insert("patch".into(), json!("juno-unison"));
        entry.insert("mono".into(), json!(true));
    } else {
        entry.insert("patch".into(), json!("juno"));
        entry.insert("polyphony".into(), json!(VOICES));
    }
    entry.insert("dynamics".into(), json!(0.5));
    entry.insert("gain".into(), json!(gain));
    Ok(entry)
}
