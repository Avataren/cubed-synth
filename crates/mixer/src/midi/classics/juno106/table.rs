//! The sounds of `sounds.json` by name, so that a list of them reads none of it.
//!
//! Written by a test: `PRESETS_WRITE=1 cargo test -p cubed-mixer --features songs presets_table`.

use crate::midi::classics::SoundRow;
use crate::midi::presets::KitRow;

#[rustfmt::skip]
pub(super) const SOUNDS: &[SoundRow] = &[
    SoundRow { id: "harbour-strings", name: "Harbour Strings", category: "Strings", note: 60, held: true, macros: 0b0111, tags: &["ensemble", "pwm"] },
    SoundRow { id: "frost-quartet", name: "Frost Quartet", category: "Strings", note: 67, held: true, macros: 0b0111, tags: &["thin", "high"] },
    SoundRow { id: "slow-curtain", name: "Slow Curtain", category: "Strings", note: 60, held: true, macros: 0b0111, tags: &["ensemble", "slow"] },
    SoundRow { id: "cellos-at-dusk", name: "Cellos at Dusk", category: "Strings", note: 43, held: true, macros: 0b0111, tags: &["low", "warm"] },
    SoundRow { id: "glass-tide", name: "Glass Tide", category: "Pads", note: 60, held: true, macros: 0b0111, tags: &["resonant", "slow"] },
    SoundRow { id: "northern-sky", name: "Northern Sky", category: "Pads", note: 57, held: true, macros: 0b0111, tags: &["sweep", "slow", "noise"] },
    SoundRow { id: "breathing-room", name: "Breathing Room", category: "Pads", note: 60, held: true, macros: 0b0111, tags: &["pwm", "soft"] },
    SoundRow { id: "velvet-fog", name: "Velvet Fog", category: "Pads", note: 53, held: true, macros: 0b0111, tags: &["dark", "warm", "low"] },
    SoundRow { id: "inverted-dawn", name: "Inverted Dawn", category: "Pads", note: 60, held: true, macros: 0b0111, tags: &["sweep", "inverted"] },
    SoundRow { id: "choir-of-tubes", name: "Choir of Tubes", category: "Pads", note: 64, held: true, macros: 0b0111, tags: &["voice", "resonant"] },
    SoundRow { id: "tin-parade", name: "Tin Parade", category: "Brass", note: 60, held: true, macros: 0b0111, tags: &["bright", "stab"] },
    SoundRow { id: "soft-horns", name: "Soft Horns", category: "Brass", note: 55, held: true, macros: 0b0111, tags: &["warm", "round"] },
    SoundRow { id: "stadium-fanfare", name: "Stadium Fanfare", category: "Brass", note: 60, held: true, macros: 0b0111, tags: &["bright", "big"] },
    SoundRow { id: "rubber-floor", name: "Rubber Floor", category: "Bass", note: 36, held: true, macros: 0b0111, tags: &["funk", "resonant"] },
    SoundRow { id: "elastic-acid", name: "Elastic Acid", category: "Bass", note: 36, held: true, macros: 0b0111, tags: &["resonant", "squelch"] },
    SoundRow { id: "cellar-door", name: "Cellar Door", category: "Bass", note: 33, held: true, macros: 0b0111, tags: &["deep", "sub", "round"] },
    SoundRow { id: "picket-bass", name: "Picket Bass", category: "Bass", note: 40, held: true, macros: 0b0111, tags: &["pick", "thin"] },
    SoundRow { id: "low-tide-drone", name: "Low Tide Drone", category: "Bass", note: 33, held: true, macros: 0b0111, tags: &["pwm", "slow"] },
    SoundRow { id: "paper-kite", name: "Paper Kite", category: "Leads", note: 72, held: true, macros: 0b0111, tags: &["vibrato"] },
    SoundRow { id: "whistling-wire", name: "Whistling Wire", category: "Leads", note: 79, held: true, macros: 0b0111, tags: &["sine", "whistle", "resonant"] },
    SoundRow { id: "brass-knuckle", name: "Brass Knuckle", category: "Leads", note: 60, held: true, macros: 0b0111, tags: &["bright", "hard"] },
    SoundRow { id: "hollow-reed", name: "Hollow Reed", category: "Leads", note: 67, held: true, macros: 0b0111, tags: &["square", "soft"] },
    SoundRow { id: "postcard-piano", name: "Postcard Piano", category: "Keys", note: 60, held: true, macros: 0b0111, tags: &["electric", "soft"] },
    SoundRow { id: "clockwork-clav", name: "Clockwork Clav", category: "Keys", note: 57, held: true, macros: 0b0111, tags: &["funk", "thin"] },
    SoundRow { id: "chapel-floor", name: "Chapel Floor", category: "Keys", note: 60, held: true, macros: 0b0111, tags: &["organ"] },
    SoundRow { id: "drawbar-fog", name: "Drawbar Fog", category: "Keys", note: 60, held: true, macros: 0b0111, tags: &["organ", "percussive"] },
    SoundRow { id: "harp-of-wires", name: "Harp of Wires", category: "Keys", note: 67, held: true, macros: 0b0111, tags: &["pluck", "bright"] },
    SoundRow { id: "pizzicato-rain", name: "Pizzicato Rain", category: "Keys", note: 72, held: true, macros: 0b0111, tags: &["pluck", "short"] },
    SoundRow { id: "ice-lantern", name: "Ice Lantern", category: "Bells", note: 72, held: true, macros: 0b0111, tags: &["resonant", "glass"] },
    SoundRow { id: "thumb-garden", name: "Thumb Garden", category: "Bells", note: 67, held: true, macros: 0b0111, tags: &["kalimba", "soft"] },
    SoundRow { id: "distant-surf", name: "Distant Surf", category: "Effects", note: 60, held: true, macros: 0b0111, tags: &["noise", "sea", "slow"] },
    SoundRow { id: "night-helicopter", name: "Night Helicopter", category: "Effects", note: 48, held: true, macros: 0b0111, tags: &["noise", "rotor"] },
    SoundRow { id: "signal-tower", name: "Signal Tower", category: "Effects", note: 72, held: true, macros: 0b0111, tags: &["siren", "alarm"] },
    SoundRow { id: "falling-lantern", name: "Falling Lantern", category: "Effects", note: 72, held: true, macros: 0b0111, tags: &["sweep", "whistle", "fall"] },
    SoundRow { id: "rain-ladder", name: "Rain Ladder", category: "Arpeggios", note: 60, held: true, macros: 0b0111, tags: &["arpeggio", "pluck", "up"] },
    SoundRow { id: "carousel-lamps", name: "Carousel Lamps", category: "Arpeggios", note: 60, held: true, macros: 0b0111, tags: &["arpeggio", "soft", "triplet"] },
    SoundRow { id: "scattered-stars", name: "Scattered Stars", category: "Arpeggios", note: 60, held: true, macros: 0b0111, tags: &["arpeggio", "random", "short"] },
];

#[rustfmt::skip]
pub(super) const KITS: &[KitRow] = &[
];
