//! The sounds of `sounds.json` by name, so that a list of them reads none of it.
//!
//! Written by a test: `PRESETS_WRITE=1 cargo test -p cubed-mixer --features songs presets_table`.

use crate::midi::classics::SoundRow;
use crate::midi::presets::KitRow;

#[rustfmt::skip]
pub(super) const SOUNDS: &[SoundRow] = &[
    SoundRow { id: "plain-saw", name: "Plain Saw", category: "Bass", note: 36, held: true, macros: 0b1111, tags: &["warm"] },
    SoundRow { id: "plain-square", name: "Plain Square", category: "Bass", note: 36, held: true, macros: 0b1111, tags: &["hollow"] },
    SoundRow { id: "wet-boots", name: "Wet Boots", category: "Bass", note: 36, held: true, macros: 0b1111, tags: &["squelch"] },
    SoundRow { id: "rubber-stamp", name: "Rubber Stamp", category: "Bass", note: 36, held: true, macros: 0b1111, tags: &["bouncy", "short"] },
    SoundRow { id: "velvet-floor", name: "Velvet Floor", category: "Bass", note: 36, held: true, macros: 0b1111, tags: &["soft", "round"] },
    SoundRow { id: "short-fuse", name: "Short Fuse", category: "Bass", note: 36, held: true, macros: 0b1111, tags: &["short", "pluck"] },
    SoundRow { id: "slow-curtain", name: "Slow Curtain", category: "Bass", note: 36, held: true, macros: 0b1111, tags: &["sweep", "long"] },
    SoundRow { id: "open-hatch", name: "Open Hatch", category: "Bass", note: 36, held: true, macros: 0b1111, tags: &["bright"] },
    SoundRow { id: "hollow-log", name: "Hollow Log", category: "Bass", note: 36, held: true, macros: 0b1111, tags: &["woody"] },
    SoundRow { id: "under-the-pier", name: "Under the Pier", category: "Bass", note: 36, held: true, macros: 0b1111, tags: &["deep", "sub"] },
    SoundRow { id: "elbow-grease", name: "Elbow Grease", category: "Bass", note: 36, held: true, macros: 0b1111, tags: &["nasal", "resonant"] },
    SoundRow { id: "burnt-toast", name: "Burnt Toast", category: "Driven", note: 36, held: true, macros: 0b1111, tags: &["distortion", "pedal"] },
    SoundRow { id: "chain-link", name: "Chain Link", category: "Driven", note: 36, held: true, macros: 0b1111, tags: &["distortion", "pedal", "square"] },
    SoundRow { id: "basement-stack", name: "Basement Stack", category: "Driven", note: 36, held: true, macros: 0b1111, tags: &["amplifier", "guitar"] },
    SoundRow { id: "rust-bucket", name: "Rust Bucket", category: "Driven", note: 36, held: true, macros: 0b1111, tags: &["fuzz"] },
    SoundRow { id: "hot-input", name: "Hot Input", category: "Driven", note: 36, held: true, macros: 0b1111, tags: &["overdrive", "filter"] },
    SoundRow { id: "glass-wasp", name: "Glass Wasp", category: "Lead", note: 60, held: true, macros: 0b1111, tags: &["echo", "high"] },
    SoundRow { id: "night-bird", name: "Night Bird", category: "Lead", note: 60, held: true, macros: 0b1111, tags: &["whistle", "singing", "filter"] },
    SoundRow { id: "long-goodbye", name: "Long Goodbye", category: "Lead", note: 60, held: true, macros: 0b1111, tags: &["slide", "portamento"] },
    SoundRow { id: "hand-on-the-knob", name: "Hand on the Knob", category: "Lead", note: 36, held: true, macros: 0b1111, tags: &["drone", "filter", "moving"] },
    SoundRow { id: "first-train", name: "First Train", category: "Patterns", note: 36, held: true, macros: 0b1111, tags: &[] },
    SoundRow { id: "wrong-stairs", name: "Wrong Stairs", category: "Patterns", note: 36, held: true, macros: 0b1111, tags: &["square"] },
    SoundRow { id: "tin-roof", name: "Tin Roof", category: "Patterns", note: 36, held: true, macros: 0b1111, tags: &["fast"] },
    SoundRow { id: "slow-drip", name: "Slow Drip", category: "Patterns", note: 36, held: true, macros: 0b1111, tags: &["slow"] },
    SoundRow { id: "three-legs", name: "Three Legs", category: "Patterns", note: 36, held: true, macros: 0b1111, tags: &["triplets", "shuffle"] },
    SoundRow { id: "loose-wire", name: "Loose Wire", category: "Patterns", note: 36, held: true, macros: 0b1111, tags: &["slides"] },
    SoundRow { id: "odd-socks", name: "Odd Socks", category: "Patterns", note: 36, held: true, macros: 0b1111, tags: &["fifteen", "steps", "odd"] },
    SoundRow { id: "grit-road", name: "Grit Road", category: "Patterns", note: 36, held: true, macros: 0b1111, tags: &["distortion", "pedal"] },
    SoundRow { id: "night-tunnel", name: "Night Tunnel", category: "Patterns", note: 36, held: true, macros: 0b1111, tags: &["echo"] },
    SoundRow { id: "opening-doors", name: "Opening Doors", category: "Patterns", note: 36, held: true, macros: 0b1111, tags: &["filter", "opens", "moving"] },
    SoundRow { id: "broken-lift", name: "Broken Lift", category: "Patterns", note: 36, held: true, macros: 0b1111, tags: &["fuzz", "amplifier"] },
    SoundRow { id: "two-left-feet", name: "Two Left Feet", category: "Patterns", note: 36, held: true, macros: 0b1111, tags: &["swing"] },
];

#[rustfmt::skip]
pub(super) const KITS: &[KitRow] = &[
];
