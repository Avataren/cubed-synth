//! The sound chip of the Commodore 64, MOS Technology's 6581 and 8580, played by the node `sid`.
//!
//! A voice is an object of settings of the node by their names, and what follows is short for
//! several of them. What it leaves out is as the node has it.
//!
//! ```json
//! {"adsr": [0, 9, 6, 4], "wave": "noise@C5 |: pulse+0/4/7 :|", "pulse": "768 |: 1792*64 768*64 :|",
//!  "filter": "Low", "resonance": 10, "cutoff": "896 128*48", "vibrato": [20, 6, 16], "osc2": "with +12 ~5"}
//! ```
//!
//! | key | |
//! |---|---|
//! | `adsr` | the envelope's four registers, 0 to 15 |
//! | `wave` | the wave table, a word for a row ([`text`]) |
//! | `first` | the control byte of the first frame as such a word: `test` |
//! | `pulse`, `cutoff` | a number, or its table: where it begins, then where it goes in how many frames |
//! | `vibrato` | its depth, or a list: depth, frames each way, frames before it |
//! | `osc2`, `osc3` | `with` the first one's steps, `drives` the next one unheard, or a waveform of its own; then `+7` semitones, `~5` steps of the register, `%300` of pulse width beside the first |
//! | `patch` | which patch of `patches.json` it is played by; without it, the one whose knobs suit it |
//! | `fine` | `true`: that patch at twice the rate, for high notes of waves with corners (saws, pulses, sync, ring); not with the filter |
//! | `lost` | what of an instrument from a file is not in it, in words ([`convert`]) |
//! | `polyphony`, `mono`, `legato`, `glide`, `glides`, `dynamics`, `one_shot`, `bend`, `transpose` | as a program of a bank has them |

mod convert;
mod files;
mod table;
mod text;
mod voice;

use super::super::presets::PresetSource;
use super::Classic;

pub(super) const SID: Classic = Classic {
    source: PresetSource::Sid,
    ready: true,
    tags: &["sid", "c64", "commodore", "chip", "chiptune", "synth"],
    patches: include_str!("patches.json"),
    sounds: include_str!("sounds.json"),
    rows: table::SOUNDS,
    kits: table::KITS,
    program: voice::program,
    read: files::read,
};
