//! The Roland TB-303, a bass synthesizer with a sequencer, of 1981.

mod table;

use super::super::presets::PresetSource;
use super::{no_voices, reads_none, Classic};

pub(super) const TB303: Classic = Classic {
    source: PresetSource::Tb303,
    ready: false,
    tags: &["303", "roland", "acid", "analog", "synth"],
    patches: include_str!("patches.json"),
    sounds: include_str!("sounds.json"),
    rows: table::SOUNDS,
    kits: table::KITS,
    program: no_voices,
    read: reads_none,
};
