//! The Yamaha TX81Z, an FM synthesizer of 1987, four operators with eight waves.
//!
//! A voice in `sounds.json` has the instrument's own numbers, as its panel shows them:
//!
//! | key | |
//! |---|---|
//! | `algorithm`, `feedback`, `transpose`, `reverb` | 1 to 8, 0 to 7, -24 to 24 semitones, 0 to 7 |
//! | `lfo_wave` | 0 saw up, 1 square, 2 triangle, 3 sample and hold |
//! | `lfo_speed`, `lfo_delay`, `lfo_sync` | 0 to 99, 0 to 99, 1 to begin with every key |
//! | `lfo_pitch`, `lfo_level`, `pitch_sense`, `level_sense` | how deep it is, 0 to 99, and how much the voice feels of it, 0 to 7 and 0 to 3 |
//! | `wheel_pitch`, `wheel_level` | what the modulation wheel adds to these depths, 0 to 99 |
//! | `mono`, `portamento` | 1 for one note at a time, 0 to 99 |
//! | `operators` | four, the first of them operator 1 |
//!
//! and an operator
//!
//! | key | |
//! |---|---|
//! | `wave` | 1 to 8 |
//! | `coarse`, `fine` | the number of its ratio, 0 to 63 (4 is 1.00, 8 is 2.00, 13 is 4.00), and 0 to 15 sixteenths more |
//! | `fixed`, `range` | 1 for a pitch of its own, 8 to 255 Hz by the two above, doubled up to 7 times |
//! | `detune`, `level`, `velocity` | -3 to 3, 0 to 99, 0 to 7 |
//! | `level_scaling`, `rate_scaling` | 0 to 99, 0 to 3 |
//! | `envelope` | attack rate, first decay rate, its level, second decay rate, release rate |
//! | `shift`, `tremolo` | 0 to 3 (off, 48, 24, 12 dB), 1 to feel the LFO |
//!
//! What is left out is as in a new voice: algorithm 1, silent operators at a ratio of 1. Two
//! voices sound together where a sound has `"voice": {"both": [.., ..], "apart": cents}`, as
//! two instruments of one of the TX81Z's performances do.

mod table;
mod voice;

use serde_json::{json, Map, Value};

use super::super::presets::PresetSource;
use super::Classic;
use voice::Tx81zVoice;

/// How much louder the patches are than their programs: a voice ends where it falls below a
/// fixed level, and the releases of this instrument are heard for longer than that.
const INSIDE: f64 = 8.0;

pub(super) const TX81Z: Classic = Classic {
    source: PresetSource::Tx81z,
    ready: false,
    tags: &["tx", "yamaha", "fm", "synth"],
    patches: include_str!("patches.json"),
    sounds: include_str!("sounds.json"),
    rows: table::SOUNDS,
    kits: table::KITS,
    program,
    read: voice::read,
};

/// A voice, or two at once, as a program: the patch with every setting of its node.
fn program(value: &Value) -> Result<Map<String, Value>, String> {
    let set = |node: &str, voice: &Tx81zVoice| -> Vec<Value> {
        let settings = voice.settings().into_iter();
        settings.map(|(key, v)| json!([node, key, v])).collect()
    };
    let (voice, patch, set) = if let Some(both) = value.get("both") {
        let both = both.as_array().map(Vec::as_slice);
        let Some([one, two]) = both else {
            return Err("'both' is a list of two voices".into());
        };
        let apart = value.get("apart").and_then(Value::as_f64).unwrap_or(0.0);
        let [one, two] = [Tx81zVoice::from_json(one)?, Tx81zVoice::from_json(two)?];
        let mut set = [set("TX81Z", &one), set("Second TX81Z", &two)].concat();
        set.push(json!(["TX81Z", "detune_cents", -0.5 * apart]));
        set.push(json!(["Second TX81Z", "detune_cents", 0.5 * apart]));
        (one, "tx81z-two", set)
    } else {
        let voice = Tx81zVoice::from_json(value)?;
        let set = set("TX81Z", &voice);
        (voice, "tx81z", set)
    };
    let program = json!({
        "patch": patch,
        "set": set,
        "gain": 1.0 / INSIDE,
        "polyphony": 12,
        // A velocity goes to the operators that feel it, and to nothing else.
        "dynamics": 0,
        // The wheel is the voice's own LFO's.
        "vibrato": {"wheel": 0},
        "mono": voice.mono,
        "legato": voice.mono,
        "glide": voice.glide(),
    });
    Ok(program.as_object().cloned().unwrap_or_default())
}
