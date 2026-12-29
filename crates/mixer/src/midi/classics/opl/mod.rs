//! The FM chips of the AdLib card and the Sound Blaster, Yamaha's OPL2 and OPL3, played by the node
//! `opl`.
//!
//! A voice is an object of settings of the node by their names, and of these, which are shorter:
//!
//! | key | |
//! |---|---|
//! | `op1` to `op4` | an operator: `mult` 0 to 15 (0 is a half), `level` 0 to 63, `env` its attack, decay, sustain and release, 0 to 15, `wave` 0 to 7, `ksl` 0 to 3 (softer up the keys, as the register counts), and `ksr`, `hold`, `tremolo`, `vibrato`, on or off. 63 and 15 are the loudest and the fastest. What is left out: a multiple of 1, the level 63, a sine, held, the rest off |
//! | `table` | up to 16 rows `[note, steps, modulation]`: the note in semitones from the key, a fixed one as `"C-4"` (middle C), or `null` for the one before; one step and no modulation if those are left out |
//! | `registers` | the eleven bytes of two operators in hexadecimal, or twenty-two: the way every file of the time has them (`voice.rs` says in which order). What else is said goes over them |
//! | `place` | where a bank of General MIDI has it: `{"program": 5, "bank": 0}` or `{"key": 38}`. Only what is read from a file says it |
//!
//! ```json
//! {"op1": {"mult": 1, "level": 45, "env": [15, 6, 9, 7], "wave": 1},
//!  "op2": {"env": [15, 3, 12, 8]}, "feedback": 6, "table": [[0], [12], [0]], "loop": 3}
//! ```
//!
//! `op3` and `op4` make it a voice of four operators, `"mode": "Two voices of 2"` two voices side
//! by side. With `beat_steps` the table goes at the song's tempo. The level follows the velocity
//! as the chip can do it, in steps of 0.75 dB, and not outside of the patch.
//!
//! `sounds.json` has a set of General MIDI made for this chip here, 128 programs in the category
//! "General MIDI" and a drum kit, and sounds of our own beside it. None of them is from a game or
//! from the banks that came with a card or a driver.

mod files;
mod table;
#[cfg(test)]
mod tests;
mod voice;

use serde_json::{json, Map, Value};

use super::super::presets::PresetSource;
use super::Classic;

pub(super) const OPL: Classic = Classic {
    source: PresetSource::Opl,
    ready: true,
    tags: &[
        "adlib",
        "opl",
        "opl2",
        "opl3",
        "sound blaster",
        "fm",
        "chip",
        "chiptune",
        "synth",
    ],
    patches: include_str!("patches.json"),
    sounds: include_str!("sounds.json"),
    rows: table::SOUNDS,
    kits: table::KITS,
    program,
    read: files::read,
};

/// How much louder the patch is than its program: a voice ends where it falls below a fixed
/// level, and the chip's releases are heard for longer than that.
const INSIDE: f64 = 8.0;
/// How many steps of the modulation the brightness and the resonance add at rest, which the patch
/// takes away before.
const REACH: f64 = 18.0;

/// A voice as a program of the patch that has the node.
fn program(voice: &Value) -> Result<Map<String, Value>, String> {
    let mut settings = voice::settings(voice)?;
    let patch = patch(&settings);
    let modulation = settings.get("modulation").map_or(Some(0.0), Value::as_f64);
    let modulation = modulation.ok_or("'modulation' is a number")? - REACH;
    settings.insert("modulation".into(), json!(modulation.max(-63.0)));

    let set = settings
        .iter()
        .map(|(key, value)| json!(["OPL", key, value]));
    let mut program = Map::new();
    program.insert("patch".into(), json!(patch));
    program.insert("set".into(), set.collect());
    program.insert("gain".into(), json!(1.0 / INSIDE));
    program.insert("polyphony".into(), json!(16));
    // The chip does it, in its own steps.
    program.insert("dynamics".into(), json!(0));
    Ok(program)
}

/// The patch whose knobs find something to move in a voice (the example `classics` describes
/// them).
fn patch(settings: &Map<String, Value>) -> String {
    // A choice is a number, or the name of an option.
    let choice = |key: &str, options: &[&str]| match settings.get(key) {
        Some(Value::String(name)) => options.iter().position(|o| o == name).unwrap_or(0),
        Some(Value::Bool(on)) => *on as usize,
        Some(number) => number.as_f64().unwrap_or(0.0) as usize,
        None => 0,
    };
    let drums = ["", "Bass drum", "Snare drum", "Tom", "Cymbal", "Hi-hat"];
    match choice("drum", &drums) {
        0 => (),
        4 | 5 => return "opl-cymbal".into(),
        _ => return "opl-drum".into(),
    }
    let both = |key: &str| choice(key, &["", "Both are heard"]) == 1;
    let side = match choice("mode", &["2 operators", "4 operators", "Two voices of 2"]) {
        0 => both("connection"),
        2 => both("connection") && both("connection2"),
        _ => false,
    };
    let two = choice("mode", &["", "", "Two voices of 2"]) == 2;
    let kind = match (side, two) {
        (true, _) => "opl-side",
        (_, true) => "opl-two",
        _ => "opl",
    };
    let feedback = settings.get("feedback").and_then(Value::as_f64);
    let calm = if feedback.unwrap_or(0.0) < 3.0 {
        "-calm"
    } else {
        ""
    };
    format!("{kind}{calm}")
}
