//! The sounds of `sounds.json` by name, so that a list of them reads none of it.
//!
//! Written by a test: `PRESETS_WRITE=1 cargo test -p cubed-mixer --features songs presets_table`.

use crate::midi::classics::SoundRow;
use crate::midi::presets::KitRow;

#[rustfmt::skip]
pub(super) const SOUNDS: &[SoundRow] = &[
    SoundRow { id: "plain", name: "Plain", category: "Lead", note: 60, held: true, macros: 0b0111, tags: &[] },
];

#[rustfmt::skip]
pub(super) const KITS: &[KitRow] = &[
];
