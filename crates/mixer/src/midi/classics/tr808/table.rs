//! The sounds of `sounds.json` by name, so that a list of them reads none of it.
//!
//! Written by a test: `PRESETS_WRITE=1 cargo test -p cubed-mixer --features songs presets_table`.

use crate::midi::classics::SoundRow;
use crate::midi::presets::{DrumRow, KitRow};

#[rustfmt::skip]
pub(super) const SOUNDS: &[SoundRow] = &[
    SoundRow { id: "stand-in", name: "Stand-in", category: "Stand-ins", note: 60, held: true, macros: 0b0001, tags: &[] },
];

#[rustfmt::skip]
pub(super) const KITS: &[KitRow] = &[
    KitRow { program: 0, name: "Stand-in Kit", keys: 3, drums: &[
        DrumRow { key: 36, name: "Low", note: 36, held: false, macros: 0b0000 },
        DrumRow { key: 38, name: "Middle", note: 60, held: false, macros: 0b0000 },
        DrumRow { key: 42, name: "High", note: 84, held: false, macros: 0b0000 },
    ] },
];
