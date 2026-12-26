//! The sounds of `sounds.json` by name, so that a list of them reads none of it.
//!
//! Written by a test: `PRESETS_WRITE=1 cargo test -p cubed-mixer --features songs presets_table`.

use crate::midi::classics::SoundRow;
use crate::midi::presets::KitRow;

#[rustfmt::skip]
pub(super) const SOUNDS: &[SoundRow] = &[
    SoundRow { id: "rubber-step", name: "Rubber Step", category: "Bass", note: 36, held: true, macros: 0b0011, tags: &["bass", "round", "pluck"] },
    SoundRow { id: "hollow-post", name: "Hollow Post", category: "Bass", note: 36, held: true, macros: 0b0011, tags: &["bass", "hollow"] },
    SoundRow { id: "long-fingers", name: "Long Fingers", category: "Bass", note: 36, held: true, macros: 0b0011, tags: &["bass", "fretless", "mono", "glide"] },
    SoundRow { id: "wire-pop", name: "Wire Pop", category: "Bass", note: 36, held: true, macros: 0b0011, tags: &["bass", "slap", "bright"] },
    SoundRow { id: "square-foot", name: "Square Foot", category: "Bass", note: 36, held: true, macros: 0b0011, tags: &["bass", "synth", "held"] },
    SoundRow { id: "glass-tine", name: "Glass Tine", category: "Keys", note: 60, held: true, macros: 0b0011, tags: &["electric piano", "bell"] },
    SoundRow { id: "velvet-tine", name: "Velvet Tine", category: "Keys", note: 60, held: true, macros: 0b0011, tags: &["electric piano", "soft", "tremolo"] },
    SoundRow { id: "reed-keys", name: "Reed Keys", category: "Keys", note: 60, held: true, macros: 0b0011, tags: &["electric piano", "reed", "bark"] },
    SoundRow { id: "parlour-upright", name: "Parlour Upright", category: "Keys", note: 60, held: true, macros: 0b0011, tags: &["piano", "upright"] },
    SoundRow { id: "clatter-clav", name: "Clatter Clav", category: "Keys", note: 60, held: true, macros: 0b0011, tags: &["clavinet", "funk", "short"] },
    SoundRow { id: "two-quills", name: "Two Quills", category: "Keys", note: 60, held: true, macros: 0b0011, tags: &["harpsichord", "bright"] },
    SoundRow { id: "four-bars", name: "Four Bars", category: "Organ", note: 60, held: true, macros: 0b0011, tags: &["organ", "drawbar", "percussion"] },
    SoundRow { id: "seaside-combo", name: "Seaside Combo", category: "Organ", note: 60, held: true, macros: 0b0011, tags: &["organ", "combo", "reedy"] },
    SoundRow { id: "loft-pipes", name: "Loft Pipes", category: "Organ", note: 60, held: true, macros: 0b0011, tags: &["organ", "pipe", "flutes"] },
    SoundRow { id: "front-row", name: "Front Row", category: "Brass", note: 60, held: true, macros: 0b0011, tags: &["brass", "section"] },
    SoundRow { id: "round-horn", name: "Round Horn", category: "Brass", note: 60, held: true, macros: 0b0011, tags: &["brass", "horn", "soft"] },
    SoundRow { id: "wide-fanfare", name: "Wide Fanfare", category: "Brass", note: 60, held: true, macros: 0b0011, tags: &["brass", "section", "wide"] },
    SoundRow { id: "slow-bows", name: "Slow Bows", category: "Strings", note: 60, held: true, macros: 0b0011, tags: &["strings", "ensemble", "slow"] },
    SoundRow { id: "two-desks", name: "Two Desks", category: "Strings", note: 60, held: true, macros: 0b0011, tags: &["strings", "ensemble", "wide"] },
    SoundRow { id: "paper-choir", name: "Paper Choir", category: "Pad", note: 60, held: true, macros: 0b0011, tags: &["pad", "voices", "soft"] },
    SoundRow { id: "slow-glass", name: "Slow Glass", category: "Pad", note: 60, held: true, macros: 0b0011, tags: &["pad", "glass", "moving"] },
    SoundRow { id: "far-harbour", name: "Far Harbour", category: "Pad", note: 60, held: true, macros: 0b0011, tags: &["pad", "wide", "slow"] },
    SoundRow { id: "straight-square", name: "Straight Square", category: "Lead", note: 72, held: true, macros: 0b0011, tags: &["lead", "square", "mono"] },
    SoundRow { id: "torn-saw", name: "Torn Saw", category: "Lead", note: 72, held: true, macros: 0b0011, tags: &["lead", "saw", "mono", "hard"] },
    SoundRow { id: "tin-harp", name: "Tin Harmonica", category: "Lead", note: 72, held: true, macros: 0b0011, tags: &["lead", "harmonica", "reedy"] },
    SoundRow { id: "cane-flute", name: "Cane Flute", category: "Lead", note: 72, held: true, macros: 0b0011, tags: &["lead", "flute", "breath"] },
    SoundRow { id: "high-tower", name: "High Tower", category: "Bells", note: 60, held: true, macros: 0b0011, tags: &["bell", "tubular"] },
    SoundRow { id: "comb-box", name: "Comb Box", category: "Bells", note: 72, held: true, macros: 0b0011, tags: &["bell", "music box", "small"] },
    SoundRow { id: "rosewood", name: "Rosewood", category: "Bells", note: 60, held: true, macros: 0b0011, tags: &["mallet", "marimba", "wood"] },
    SoundRow { id: "thumb-tines", name: "Thumb Tines", category: "Bells", note: 60, held: true, macros: 0b0011, tags: &["mallet", "kalimba", "plucked"] },
    SoundRow { id: "motor-bars", name: "Motor Bars", category: "Bells", note: 60, held: true, macros: 0b0011, tags: &["mallet", "vibraphone", "tremolo"] },
    SoundRow { id: "oil-drum", name: "Oil Drum", category: "Bells", note: 60, held: true, macros: 0b0011, tags: &["mallet", "steel drum"] },
    SoundRow { id: "shore", name: "Shore", category: "Effects", note: 60, held: true, macros: 0b0011, tags: &["effect", "noise", "sea"] },
    SoundRow { id: "coin-door", name: "Coin Door", category: "Effects", note: 72, held: true, macros: 0b0011, tags: &["effect", "arcade", "game"] },
    SoundRow { id: "hull-knock", name: "Hull Knock", category: "Effects", note: 48, held: true, macros: 0b0011, tags: &["drum", "tom", "metal"] },
    SoundRow { id: "loom-of-wood", name: "Loom of Wood", category: "Arpeggios", note: 60, held: true, macros: 0b0011, tags: &["arpeggio", "mallet", "rests"] },
    SoundRow { id: "night-gallop", name: "Night Gallop", category: "Arpeggios", note: 36, held: true, macros: 0b0011, tags: &["arpeggio", "bass", "rests"] },
];

#[rustfmt::skip]
pub(super) const KITS: &[KitRow] = &[
];
