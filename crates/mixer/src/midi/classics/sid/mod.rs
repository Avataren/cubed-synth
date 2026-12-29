//! The sound chip of the Commodore 64, MOS Technology's 6581 and 8580, played by the node `sid`.
//!
//! A voice is an object of settings of the node by their names. What it leaves out is as the node
//! has it.

mod table;

use serde_json::{json, Map, Value};

use super::super::presets::PresetSource;
use super::{reads_none, Classic};

pub(super) const SID: Classic = Classic {
    source: PresetSource::Sid,
    ready: false,
    tags: &["sid", "c64", "commodore", "chip", "chiptune", "synth"],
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
        .map(|(key, value)| json!(["SID", key, value]))
        .collect();
    let mut program = Map::new();
    program.insert("patch".into(), json!("sid"));
    program.insert("set".into(), Value::Array(set));
    Ok(program)
}
