//! The Roland TB-303, a bass synthesizer with a sequencer, of 1981.
//!
//! The instrument stores no sounds: a sound is where its six knobs and its switch stand. What it
//! stores are patterns, 64 of them, and it has no way to send them. So a voice here is a panel
//! ([`panel`]): the knobs, the tempo, and a pattern if it has one. Files of patterns exist for a
//! close copy of the instrument, and those are read ([`files`]).

mod files;
mod panel;
mod table;
#[cfg(test)]
mod tests;

use super::super::presets::PresetSource;
use super::Classic;

pub(super) const TB303: Classic = Classic {
    source: PresetSource::Tb303,
    ready: true,
    tags: &["303", "roland", "acid", "analog", "synth"],
    patches: include_str!("patches.json"),
    sounds: include_str!("sounds.json"),
    rows: table::SOUNDS,
    kits: table::KITS,
    program: panel::program,
    read: files::read,
};
