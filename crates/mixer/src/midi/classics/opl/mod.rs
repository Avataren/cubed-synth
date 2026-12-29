//! The FM chips of the AdLib card and the Sound Blaster, Yamaha's OPL2 and OPL3, played by the node
//! `opl`.
//!
//! A voice is an object of settings of the node by their names. What it leaves out is as the node
//! has it.

mod table;

use serde_json::{json, Map, Value};

use super::super::presets::PresetSource;
use super::{reads_none, Classic};

pub(super) const OPL: Classic = Classic {
    source: PresetSource::Opl,
    ready: false,
    tags: &[
        "adlib",
        "opl",
        "opl2",
        "opl3",
        "sound blaster",
        "fm",
        "chip",
        "chiptune",
        "synth",
    ],
    patches: include_str!("patches.json"),
    sounds: include_str!("sounds.json"),
    rows: table::SOUNDS,
    kits: table::KITS,
    program,
    read: reads_none,
};

fn program(voice: &Value) -> Result<Map<String, Value>, String> {
    let settings = voice
        .as_object()
        .ok_or("a voice is an object of settings")?;
    let set: Vec<Value> = (settings.iter())
        .map(|(key, value)| json!(["OPL", key, value]))
        .collect();
    let mut program = Map::new();
    program.insert("patch".into(), json!("opl"));
    program.insert("set".into(), Value::Array(set));
    Ok(program)
}
