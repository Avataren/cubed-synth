//! The Yamaha TX81Z, an FM synthesizer of 1987, four operators with eight waves.
//!
//! A voice in `sounds.json` has the instrument's own numbers, as its panel shows them:
//!
//! | key | |
//! |---|---|
//! | `algorithm`, `feedback`, `transpose`, `reverb` | 1 to 8, 0 to 7, -24 to 24 semitones, 0 to 7 |
//! | `lfo_wave` | 0 saw up, 1 square, 2 triangle, 3 sample and hold |
//! | `lfo_speed`, `lfo_delay`, `lfo_sync` | 0 to 99, 0 to 99, 1 to begin with every key (each note has its own) |
//! | `lfo_pitch`, `lfo_level`, `pitch_sense`, `level_sense` | how deep it is, 0 to 99, and how much the voice feels of it, 0 to 7 and 0 to 3 |
//! | `wheel_pitch`, `wheel_level` | what the modulation wheel adds to these depths, 0 to 99 |
//! | `mono`, `portamento` | 1 for one note at a time, how long a glide is, 0 to 99 |
//! | `fingered` | 1 if of one note at a time only those glide that are struck while another is held |
//! | `bend` | how far the pitch wheel bends it, 0 to 12 semitones; 2 if it is left out |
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
//! two instruments of one of the TX81Z's performances do. A performance itself is `{"play": [..],
//! "alternate": 1}`, with 1 if its one to eight instruments take turns, and of each its `voice`,
//! the `low` and `high` ends of its keys (0 to 127), `detune` (-7 to 7), `shift` (-24 to 24
//! semitones), `volume` (0 to 99) and `side` (0 both, 1 left, 2 right).

mod dump;
mod performance;
mod table;
mod voice;

use serde_json::{json, Map, Value};

use super::super::presets::PresetSource;
use super::Classic;
use performance::Performance;
use voice::Tx81zVoice;

/// How much louder the patches are than their programs: a voice ends where it falls below a
/// fixed level, and the releases of this instrument are heard for longer than that.
const INSIDE: f64 = 8.0;

pub(super) const TX81Z: Classic = Classic {
    source: PresetSource::Tx81z,
    ready: true,
    tags: &["tx", "yamaha", "fm", "synth"],
    patches: include_str!("patches.json"),
    sounds: include_str!("sounds.json"),
    rows: table::SOUNDS,
    kits: table::KITS,
    program,
    read: dump::read,
};

/// A voice, two at once or a performance as a program: the patch with every setting of its nodes.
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
    } else if value.get("play").is_some() {
        let performance = Performance::from_json(value)?;
        let set = performance.settings();
        // How notes follow each other is the first one's, for all.
        (performance.play[0].voice.clone(), "tx81z-eight", set)
    } else {
        let voice = Tx81zVoice::from_json(value)?;
        let set = set("TX81Z", &voice);
        (voice, "tx81z", set)
    };
    let mut program = json!({
        "patch": patch,
        "set": set,
        // Twice what the patches have too much, which brings most voices near the other banks.
        "gain": 2.0 / INSIDE,
        "polyphony": 12,
        // A velocity goes to the operators that feel it, and to nothing else.
        "dynamics": 0,
        // The wheel is the voice's own LFO's.
        "vibrato": {"wheel": 0},
        "mono": voice.mono,
        "legato": voice.mono,
        "glide": voice.glide(),
        "bend": voice.bend,
    });
    if voice.portamento > 0 {
        program["glides"] = json!(voice.glides().name());
    }
    Ok(program.as_object().cloned().unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;
    use cubed_dsp::modules;

    fn settings(program: &Map<String, Value>) -> Vec<(String, String, Value)> {
        let set = program["set"].as_array().unwrap();
        let text = |v: &Value| v.as_str().unwrap().to_owned();
        let one = |s: &Value| (text(&s[0]), text(&s[1]), s[2].clone());
        set.iter().map(one).collect()
    }

    /// A setting that the node does not have would be passed over in silence, and one that a
    /// voice leaves out would be the node's own.
    #[test]
    fn a_voice_sets_everything_the_node_has() {
        let program = program(&Tx81zVoice::default().json()).unwrap();
        let set: Vec<String> = settings(&program).into_iter().map(|s| s.1).collect();
        let spec = modules::spec_of("fm4").unwrap();
        for key in &set {
            assert!(spec.params.iter().any(|p| p.key == *key), "no {key}");
        }
        for param in spec.params {
            // What an instrument has no number for, and the pitch that is used if it is fixed.
            let own = [
                "active",
                "mod_depth",
                "mod_shift",
                "eg_time",
                "width",
                "gain",
                "clean",
                "converter",
                "lfo_wheel",
                "pan",
                "key_low",
                "key_high",
                "turns",
                "turn",
            ];
            let left_out = own.contains(&param.key)
                || param.key.starts_with("detune_")
                || param.key.ends_with("_hz");
            assert!(
                left_out || set.iter().any(|k| k == param.key),
                "{}",
                param.key
            );
        }
    }

    #[test]
    fn two_voices_are_two_nodes_of_a_patch() {
        let voice = |level: i32| json!({"operators": [{"level": level}, {}, {}, {}]});
        let two = json!({"both": [voice(99), voice(50)], "apart": 10});
        let two = program(&two).unwrap();
        assert_eq!(two["patch"], "tx81z-two");
        let set = settings(&two);
        for (node, key, value) in [
            ("TX81Z", "op1_level", json!(99)),
            ("Second TX81Z", "op1_level", json!(50)),
            ("TX81Z", "detune_cents", json!(-5.0)),
            ("Second TX81Z", "detune_cents", json!(5.0)),
        ] {
            let is = set.iter().find(|s| s.0 == node && s.1 == key).unwrap();
            assert_eq!(is.2, value, "{node}.{key}");
        }
        let one = |value: Value| program(&value).unwrap_err();
        assert!(one(json!({"both": [voice(1)]})).contains("two voices"));
        assert!(one(json!({"both": [voice(1), {"level": 3}]})).contains("no 'level'"));
    }

    #[test]
    fn one_note_at_a_time_glides() {
        let voice = json!({"mono": 1, "portamento": 50, "operators": [{}, {}, {}, {}]});
        let voice = program(&voice).unwrap();
        assert_eq!(
            (&voice["mono"], &voice["legato"]),
            (&json!(true), &json!(true))
        );
        let glide = voice["glide"].as_f64().unwrap();
        assert!((0.4..0.7).contains(&glide), "{glide}");
    }
}
