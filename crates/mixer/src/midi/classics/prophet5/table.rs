//! The sounds of `sounds.json` by name, so that a list of them reads none of it.
//!
//! Written by a test: `PRESETS_WRITE=1 cargo test -p cubed-mixer --features songs presets_table`.

use crate::midi::classics::SoundRow;
use crate::midi::presets::KitRow;

#[rustfmt::skip]
pub(super) const SOUNDS: &[SoundRow] = &[
    SoundRow { id: "burnished-horns", name: "Burnished Horns", category: "Brass", note: 60, held: true, macros: 0b1111, tags: &["brass", "poly", "warm"] },
    SoundRow { id: "slow-fanfare", name: "Slow Fanfare", category: "Brass", note: 55, held: true, macros: 0b1111, tags: &["brass", "swell", "poly"] },
    SoundRow { id: "quartal-stab", name: "Quartal Stab", category: "Brass", note: 57, held: true, macros: 0b1111, tags: &["brass", "fourth", "stab"] },
    SoundRow { id: "velvet-trombones", name: "Velvet Trombones", category: "Brass", note: 48, held: true, macros: 0b1111, tags: &["brass", "soft", "low"] },
    SoundRow { id: "walnut-brass", name: "Walnut Brass", category: "Brass", note: 55, held: true, macros: 0b1111, tags: &["brass", "early", "round"] },
    SoundRow { id: "night-ensemble", name: "Night Ensemble", category: "Strings", note: 60, held: true, macros: 0b1111, tags: &["strings", "ensemble", "pwm"] },
    SoundRow { id: "silver-bows", name: "Silver Bows", category: "Strings", note: 67, held: true, macros: 0b1111, tags: &["strings", "bright", "saw"] },
    SoundRow { id: "cello-row", name: "Cello Row", category: "Strings", note: 43, held: true, macros: 0b1111, tags: &["strings", "low", "bowed"] },
    SoundRow { id: "attic-strings", name: "Attic Strings", category: "Strings", note: 60, held: true, macros: 0b1111, tags: &["strings", "early", "ensemble"] },
    SoundRow { id: "tidal-pad", name: "Tidal Pad", category: "Pad", note: 55, held: true, macros: 0b1111, tags: &["pad", "slow", "motion"] },
    SoundRow { id: "harbour-lights", name: "Harbour Lights", category: "Pad", note: 60, held: true, macros: 0b1111, tags: &["pad", "warm", "soft"] },
    SoundRow { id: "glacier-choir", name: "Glacier Choir", category: "Pad", note: 62, held: true, macros: 0b1111, tags: &["pad", "vocal", "breath"] },
    SoundRow { id: "sync-aurora", name: "Sync Aurora", category: "Pad", note: 52, held: true, macros: 0b1111, tags: &["pad", "sync", "evolving"] },
    SoundRow { id: "ember-drone", name: "Ember Drone", category: "Pad", note: 43, held: true, macros: 0b1111, tags: &["pad", "dark", "fifth"] },
    SoundRow { id: "amber-piano", name: "Amber Piano", category: "Keys", note: 60, held: true, macros: 0b1111, tags: &["electric piano", "keys", "decay"] },
    SoundRow { id: "copper-clavi", name: "Copper Clavi", category: "Keys", note: 55, held: true, macros: 0b1111, tags: &["clavi", "keys", "funk"] },
    SoundRow { id: "wire-spinet", name: "Wire Spinet", category: "Keys", note: 60, held: true, macros: 0b1111, tags: &["harpsichord", "keys", "pluck"] },
    SoundRow { id: "parlour-organ", name: "Parlour Organ", category: "Keys", note: 60, held: true, macros: 0b1111, tags: &["organ", "keys", "pipe"] },
    SoundRow { id: "drawbar-spark", name: "Drawbar Spark", category: "Keys", note: 57, held: true, macros: 0b1111, tags: &["organ", "percussive", "keys"] },
    SoundRow { id: "toy-hammers", name: "Toy Hammers", category: "Keys", note: 72, held: true, macros: 0b1111, tags: &["toy piano", "keys", "bright"] },
    SoundRow { id: "rubber-floor", name: "Rubber Floor", category: "Bass", note: 36, held: true, macros: 0b1111, tags: &["bass", "funk", "resonant"] },
    SoundRow { id: "steel-girder", name: "Steel Girder", category: "Bass", note: 36, held: true, macros: 0b1111, tags: &["bass", "unison", "fat"] },
    SoundRow { id: "hollow-sub", name: "Hollow Sub", category: "Bass", note: 36, held: true, macros: 0b1111, tags: &["bass", "sub", "soft"] },
    SoundRow { id: "sync-knuckle", name: "Sync Knuckle", category: "Bass", note: 36, held: true, macros: 0b1111, tags: &["bass", "sync", "hard"] },
    SoundRow { id: "gravel-throat", name: "Gravel Throat", category: "Bass", note: 33, held: true, macros: 0b1111, tags: &["bass", "growl", "poly mod"] },
    SoundRow { id: "finger-tar", name: "Finger Tar", category: "Bass", note: 36, held: true, macros: 0b1111, tags: &["bass", "fretless", "glide"] },
    SoundRow { id: "cellar-stomp", name: "Cellar Stomp", category: "Bass", note: 36, held: true, macros: 0b1111, tags: &["bass", "early", "resonant"] },
    SoundRow { id: "torn-metal-lead", name: "Torn Metal Lead", category: "Lead", note: 67, held: true, macros: 0b1111, tags: &["lead", "sync", "poly mod"] },
    SoundRow { id: "five-lanterns", name: "Five Lanterns", category: "Lead", note: 69, held: true, macros: 0b1111, tags: &["lead", "unison", "fat"] },
    SoundRow { id: "straight-square", name: "Straight Square", category: "Lead", note: 72, held: true, macros: 0b1111, tags: &["lead", "square", "solo"] },
    SoundRow { id: "reed-whistle", name: "Reed Whistle", category: "Lead", note: 76, held: true, macros: 0b1111, tags: &["lead", "whistle", "flute"] },
    SoundRow { id: "vowel-solo", name: "Vowel Solo", category: "Lead", note: 60, held: true, macros: 0b1111, tags: &["lead", "vocal", "poly mod"] },
    SoundRow { id: "lantern-solo", name: "Lantern Solo", category: "Lead", note: 67, held: true, macros: 0b1111, tags: &["lead", "early", "resonant"] },
    SoundRow { id: "clockwork-bell", name: "Clockwork Bell", category: "Bells", note: 72, held: true, macros: 0b1111, tags: &["bell", "poly mod", "fm"] },
    SoundRow { id: "temple-bowl", name: "Temple Bowl", category: "Bells", note: 48, held: true, macros: 0b1111, tags: &["bell", "gong", "long"] },
    SoundRow { id: "frost-chimes", name: "Frost Chimes", category: "Bells", note: 76, held: true, macros: 0b1111, tags: &["bell", "chime", "resonance"] },
    SoundRow { id: "pin-box", name: "Pin Box", category: "Bells", note: 84, held: true, macros: 0b1111, tags: &["music box", "bell", "pluck"] },
    SoundRow { id: "storm-front", name: "Storm Front", category: "Effects", note: 60, held: true, macros: 0b1111, tags: &["noise", "wind", "effect"] },
    SoundRow { id: "radio-swarm", name: "Radio Swarm", category: "Effects", note: 60, held: true, macros: 0b1111, tags: &["poly mod", "machine", "effect"] },
    SoundRow { id: "falling-satellite", name: "Falling Satellite", category: "Effects", note: 72, held: true, macros: 0b1111, tags: &["drop", "space", "effect"] },
    SoundRow { id: "pulse-runner", name: "Pulse Runner", category: "Effects", note: 48, held: true, macros: 0b1111, tags: &["rhythm", "gate", "repeat"] },
    SoundRow { id: "ninth-gate", name: "Ninth Gate", category: "Effects", note: 48, held: true, macros: 0b1111, tags: &["chord", "stab", "unison"] },
    SoundRow { id: "stair-runner", name: "Stair Runner", category: "Arpeggios", note: 60, held: true, macros: 0b1111, tags: &["arpeggio", "pluck", "down", "swing"] },
    SoundRow { id: "octave-engine", name: "Octave Engine", category: "Arpeggios", note: 36, held: true, macros: 0b1111, tags: &["arpeggio", "bass", "octaves"] },
];

#[rustfmt::skip]
pub(super) const KITS: &[KitRow] = &[
];
