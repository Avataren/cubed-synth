//! The Casio CZ-101, a phase distortion synthesizer of 1984.

mod table;

use super::super::presets::PresetSource;
use super::{no_voices, reads_none, Classic};

pub(super) const CZ101: Classic = Classic {
    source: PresetSource::Cz101,
    ready: false,
    tags: &["cz", "casio", "phase distortion", "synth"],
    patches: include_str!("patches.json"),
    sounds: include_str!("sounds.json"),
    rows: table::SOUNDS,
    kits: table::KITS,
    program: no_voices,
    read: reads_none,
};
