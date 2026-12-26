//! The Roland TR-808, a drum machine of 1980.

mod table;

use super::super::presets::PresetSource;
use super::{no_voices, reads_none, Classic};

pub(super) const TR808: Classic = Classic {
    source: PresetSource::Tr808,
    ready: false,
    tags: &["808", "roland", "analog", "drum machine"],
    patches: include_str!("patches.json"),
    sounds: include_str!("sounds.json"),
    rows: table::SOUNDS,
    kits: table::KITS,
    program: no_voices,
    read: reads_none,
};
