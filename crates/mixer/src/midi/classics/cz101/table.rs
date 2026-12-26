//! The sounds of `sounds.json` by name, so that a list of them reads none of it.
//!
//! Written by a test: `PRESETS_WRITE=1 cargo test -p cubed-mixer --features songs presets_table`.

use crate::midi::classics::SoundRow;
use crate::midi::presets::KitRow;

#[rustfmt::skip]
pub(super) const SOUNDS: &[SoundRow] = &[
    SoundRow { id: "stand-in", name: "Stand-in", category: "Stand-ins", note: 60, held: true, macros: 0b0001, tags: &[] },
];

#[rustfmt::skip]
pub(super) const KITS: &[KitRow] = &[
];
