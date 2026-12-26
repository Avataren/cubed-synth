//! The Yamaha TX81Z, an FM synthesizer of 1987, four operators with eight waves.

mod table;

use super::super::presets::PresetSource;
use super::{no_voices, reads_none, Classic};

pub(super) const TX81Z: Classic = Classic {
    source: PresetSource::Tx81z,
    ready: false,
    tags: &["tx", "yamaha", "fm", "synth"],
    patches: include_str!("patches.json"),
    sounds: include_str!("sounds.json"),
    rows: table::SOUNDS,
    kits: table::KITS,
    program: no_voices,
    read: reads_none,
};
