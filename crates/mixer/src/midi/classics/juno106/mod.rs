//! The Roland Juno-106, a polyphonic synthesizer of 1984.

mod table;

use super::super::presets::PresetSource;
use super::{no_voices, reads_none, Classic};

pub(super) const JUNO106: Classic = Classic {
    source: PresetSource::Juno106,
    ready: false,
    tags: &["juno", "106", "roland", "analog", "synth"],
    patches: include_str!("patches.json"),
    sounds: include_str!("sounds.json"),
    rows: table::SOUNDS,
    kits: table::KITS,
    program: no_voices,
    read: reads_none,
};
