//! The Sequential Circuits Prophet-5, a polyphonic synthesizer of 1978.

mod table;

use super::super::presets::PresetSource;
use super::{no_voices, reads_none, Classic};

pub(super) const PROPHET5: Classic = Classic {
    source: PresetSource::Prophet5,
    ready: false,
    tags: &["prophet", "sequential", "analog", "synth"],
    patches: include_str!("patches.json"),
    sounds: include_str!("sounds.json"),
    rows: table::SOUNDS,
    kits: table::KITS,
    program: no_voices,
    read: reads_none,
};
