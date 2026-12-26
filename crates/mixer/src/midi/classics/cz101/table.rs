//! The sounds of `sounds.json` by name, so that a list of them reads none of it.
//!
//! Written by a test: `PRESETS_WRITE=1 cargo test -p cubed-mixer --features songs presets_table`.

use crate::midi::classics::SoundRow;
use crate::midi::presets::KitRow;

#[rustfmt::skip]
pub(super) const SOUNDS: &[SoundRow] = &[
    SoundRow { id: "rubber-line", name: "Rubber Line", category: "Bass", note: 36, held: true, macros: 0b0011, tags: &["analog", "round"] },
    SoundRow { id: "square-root", name: "Square Root", category: "Bass", note: 36, held: true, macros: 0b0011, tags: &["hollow", "dry"] },
    SoundRow { id: "quack-bass", name: "Quack Bass", category: "Bass", note: 36, held: true, macros: 0b0011, tags: &["resonance", "squelch", "acid"] },
    SoundRow { id: "picket", name: "Picket", category: "Bass", note: 40, held: true, macros: 0b0011, tags: &["picked", "electric"] },
    SoundRow { id: "thumb-snap", name: "Thumb Snap", category: "Bass", note: 36, held: true, macros: 0b0011, tags: &["slap", "funk"] },
    SoundRow { id: "low-tide", name: "Low Tide", category: "Bass", note: 33, held: true, macros: 0b0011, tags: &["sub", "soft"] },
    SoundRow { id: "tin-pipe-bass", name: "Tin Pipe Bass", category: "Bass", note: 36, held: true, macros: 0b0111, tags: &["metallic", "ring"] },
    SoundRow { id: "two-saws", name: "Two Saws", category: "Lead", note: 72, held: true, macros: 0b0011, tags: &["analog", "glide"] },
    SoundRow { id: "paper-square", name: "Paper Square", category: "Lead", note: 72, held: true, macros: 0b0011, tags: &["hollow", "soft"] },
    SoundRow { id: "torn-sync", name: "Torn Sync", category: "Lead", note: 60, held: true, macros: 0b0011, tags: &["resonance", "sweep", "sync"] },
    SoundRow { id: "kettle-whistle", name: "Kettle Whistle", category: "Lead", note: 79, held: true, macros: 0b0111, tags: &["sine", "pure", "breath"] },
    SoundRow { id: "reed-corner", name: "Reed Corner", category: "Lead", note: 67, held: true, macros: 0b0011, tags: &["harmonica", "reed"] },
    SoundRow { id: "fifth-wheel", name: "Fifth Wheel", category: "Lead", note: 60, held: true, macros: 0b0011, tags: &["fifths", "bright"] },
    SoundRow { id: "ring-finger", name: "Ring Finger", category: "Lead", note: 60, held: true, macros: 0b0111, tags: &["ring", "metallic", "growl"] },
    SoundRow { id: "low-winds", name: "Low Winds", category: "Brass", note: 55, held: true, macros: 0b0011, tags: &["section", "warm"] },
    SoundRow { id: "tin-fanfare", name: "Tin Fanfare", category: "Brass", note: 64, held: true, macros: 0b0011, tags: &["bright", "stab"] },
    SoundRow { id: "velvet-horn", name: "Velvet Horn", category: "Brass", note: 55, held: true, macros: 0b0011, tags: &["soft", "solo"] },
    SoundRow { id: "octave-stab", name: "Octave Stab", category: "Brass", note: 60, held: true, macros: 0b0011, tags: &["stab", "octaves"] },
    SoundRow { id: "chalk-strings", name: "Chalk Strings", category: "Strings", note: 60, held: true, macros: 0b0011, tags: &["ensemble", "section"] },
    SoundRow { id: "small-orchestra", name: "Small Orchestra", category: "Strings", note: 60, held: true, macros: 0b0011, tags: &["ensemble", "octaves"] },
    SoundRow { id: "bow-and-rosin", name: "Bow and Rosin", category: "Strings", note: 67, held: true, macros: 0b0011, tags: &["solo", "violin"] },
    SoundRow { id: "plucked-row", name: "Plucked Row", category: "Strings", note: 60, held: true, macros: 0b0011, tags: &["pizzicato", "short"] },
    SoundRow { id: "slow-lamp", name: "Slow Lamp", category: "Pad", note: 60, held: true, macros: 0b0011, tags: &["warm", "slow"] },
    SoundRow { id: "ice-window", name: "Ice Window", category: "Pad", note: 60, held: true, macros: 0b0011, tags: &["glass", "resonance"] },
    SoundRow { id: "long-sweep", name: "Long Sweep", category: "Pad", note: 48, held: true, macros: 0b0011, tags: &["resonance", "sweep", "slow"] },
    SoundRow { id: "hollow-choir", name: "Hollow Choir", category: "Pad", note: 60, held: true, macros: 0b0011, tags: &["voice", "soft"] },
    SoundRow { id: "north-wind", name: "North Wind", category: "Pad", note: 60, held: true, macros: 0b0111, tags: &["noise", "air"] },
    SoundRow { id: "two-tides", name: "Two Tides", category: "Pad", note: 60, held: true, macros: 0b0011, tags: &["moving", "stereo"] },
    SoundRow { id: "stage-light", name: "Stage Light", category: "Keys", note: 60, held: true, macros: 0b0011, tags: &["electric piano", "soft"] },
    SoundRow { id: "nickel-piano", name: "Nickel Piano", category: "Keys", note: 60, held: true, macros: 0b0011, tags: &["piano", "bright"] },
    SoundRow { id: "comb", name: "Comb", category: "Keys", note: 55, held: true, macros: 0b0011, tags: &["clavinet", "funk"] },
    SoundRow { id: "nine-stops", name: "Nine Stops", category: "Keys", note: 60, held: true, macros: 0b0011, tags: &["organ", "drawbars"] },
    SoundRow { id: "chapel-loft", name: "Chapel Loft", category: "Keys", note: 60, held: true, macros: 0b0011, tags: &["organ", "pipes"] },
    SoundRow { id: "quill-box", name: "Quill Box", category: "Keys", note: 60, held: true, macros: 0b0011, tags: &["harpsichord", "plucked"] },
    SoundRow { id: "cold-chime", name: "Cold Chime", category: "Bells", note: 72, held: true, macros: 0b0111, tags: &["ring", "metallic", "long"] },
    SoundRow { id: "tower", name: "Tower", category: "Bells", note: 55, held: true, macros: 0b0111, tags: &["ring", "tubular", "church"] },
    SoundRow { id: "sugar-glass", name: "Sugar Glass", category: "Bells", note: 84, held: true, macros: 0b0011, tags: &["music box", "small"] },
    SoundRow { id: "soft-mallet", name: "Soft Mallet", category: "Bells", note: 67, held: true, macros: 0b0011, tags: &["vibraphone", "mallet"] },
    SoundRow { id: "wood-steps", name: "Wood Steps", category: "Bells", note: 60, held: true, macros: 0b0011, tags: &["marimba", "wood", "short"] },
    SoundRow { id: "oil-drum", name: "Oil Drum", category: "Bells", note: 64, held: true, macros: 0b0111, tags: &["steel drum", "pan"] },
    SoundRow { id: "split-cane", name: "Split Cane", category: "Plucked", note: 62, held: true, macros: 0b0011, tags: &["koto", "string"] },
    SoundRow { id: "wire-harp", name: "Wire Harp", category: "Plucked", note: 67, held: true, macros: 0b0011, tags: &["harp", "bright"] },
    SoundRow { id: "dry-guitar", name: "Dry Guitar", category: "Plucked", note: 52, held: true, macros: 0b0011, tags: &["guitar", "electric"] },
    SoundRow { id: "falling-star", name: "Falling Star", category: "Effects", note: 72, held: true, macros: 0b0011, tags: &["zap", "laser"] },
    SoundRow { id: "zigzag", name: "Zigzag", category: "Effects", note: 60, held: true, macros: 0b0011, tags: &["siren", "robot"] },
    SoundRow { id: "sheet-metal", name: "Sheet Metal", category: "Effects", note: 48, held: true, macros: 0b0111, tags: &["noise", "thunder", "metal"] },
    SoundRow { id: "sea-wall", name: "Sea Wall", category: "Effects", note: 60, held: true, macros: 0b0111, tags: &["noise", "wave", "surf"] },
    SoundRow { id: "glass-escalator", name: "Glass Escalator", category: "Arpeggios", note: 60, held: true, macros: 0b0011, tags: &["arpeggio", "mallet", "up", "triplet"] },
];

#[rustfmt::skip]
pub(super) const KITS: &[KitRow] = &[
];
