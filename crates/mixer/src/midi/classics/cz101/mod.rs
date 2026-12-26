//! The Casio CZ-101, a phase distortion synthesizer of 1984, with its kin (CZ-1000, 3000, 5000, 1
//! and 230S), whose tones have the same format.
//!
//! A voice is a tone of the instrument, its 128 bytes in hexadecimal ([`tone`] says what is in
//! them), or an object of settings of the node `phase_distortion` by their names, which has the
//! numbers of the instrument's panel:
//!
//! ```json
//! {"lines": "1 and 2", "l2_cents": 8, "width": 0.5,
//!  "l1_first": "Saw", "l1_level": [[95, 99], [40, 80], [55, 0]], "l1_level_sustain": 2}
//! ```
//!
//! An envelope there is a list of its steps, a rate and a level each, the last of which goes to
//! nothing. What the object leaves out is off, or a level that is on while the key is down. With
//! a `tone` in it (the bytes again) the settings go over the tone's. The level follows the
//! velocity as it does for every program, unless the object has a `vel_level`.

mod table;
mod tone;

use serde_json::{json, Map, Value};

use super::super::presets::PresetSource;
use super::{bytes, Classic};

pub(super) const CZ101: Classic = Classic {
    source: PresetSource::Cz101,
    ready: true,
    tags: &["cz", "casio", "phase distortion", "synth"],
    patches: include_str!("patches.json"),
    sounds: include_str!("sounds.json"),
    rows: table::SOUNDS,
    kits: table::KITS,
    program,
    read: tone::read,
};

/// How much louder the patch is than its program: a voice ends where it falls below a fixed
/// level, and the instrument's releases are heard for longer than that.
const INSIDE: f64 = 8.0;

type Settings = Map<String, Value>;

/// A voice as a program: every setting of the node, so that nothing of the patch is left.
fn program(voice: &Value) -> Result<Map<String, Value>, String> {
    let mut settings = neutral();
    match voice {
        Value::Object(own) => {
            if let Some(tone) = own.get("tone") {
                settings.extend(tone::settings(&bytes(tone)?)?);
            }
            for (key, value) in own.iter().filter(|(key, _)| *key != "tone") {
                match value.as_array() {
                    Some(steps) => envelope(&mut settings, key, steps)?,
                    None => _ = settings.insert(key.clone(), value.clone()),
                }
            }
        }
        _ => settings.extend(tone::settings(&bytes(voice)?)?),
    }
    let modulates = |key: &str, none: Value| settings[key] != none && settings[key] != json!(0);
    let modulated = modulates("ring", json!(false)) || modulates("pitch_mod", json!("Off"));
    let mut entry = Map::new();
    // Where the lines modulate each other there is one more thing to turn.
    let patch = if modulated { "modulated" } else { "lines" };
    entry.insert("patch".into(), json!(patch));
    let set = settings.into_iter().map(|(key, v)| json!(["CZ", key, v]));
    entry.insert("set".into(), set.collect());
    entry.insert("gain".into(), json!(1.0 / INSIDE));
    entry.insert("polyphony".into(), json!(12));
    if voice.get("vel_level").is_some() {
        // The node does it, and not the player around it.
        entry.insert("dynamics".into(), json!(0));
    }
    Ok(entry)
}

/// All that a voice may leave out: one line, a cosine, on and off with the key.
fn neutral() -> Settings {
    let mut s = Settings::new();
    let mut put = |key: &str, value: Value| _ = s.insert(key.to_owned(), value);
    for (key, value) in [
        ("lines", json!(0)),
        ("l2_semi", json!(0)),
        ("l2_cents", json!(0)),
        ("ring", json!(false)),
        ("pitch_mod", json!("Off")),
        ("l1_silent", json!(false)),
        ("vibrato_wave", json!(0)),
        ("vibrato_delay", json!(0)),
        ("vibrato_rate", json!(50)),
        ("vibrato_depth", json!(0)),
        // The level follows the velocity outside of the patch.
        ("vel_level", json!(0)),
        ("vel_wave", json!(0)),
        ("width", json!(0)),
        ("transpose", json!(0)),
        ("env_time", json!(1)),
        ("grain", json!(false)),
    ] {
        put(key, value);
    }
    for line in ["l1", "l2"] {
        for key in ["first", "second", "window", "level_key", "wave_key"] {
            put(&format!("{line}_{key}"), json!(0));
        }
    }
    for line in ["l1", "l2"] {
        for (which, level, sustain) in [("level", 99, 1), ("wave", 99, 1), ("pitch", 0, 0)] {
            let steps = [json!([99, level]), json!([70, 0])];
            let key = format!("{line}_{which}");
            envelope(&mut s, &key, &steps).expect("two steps");
            s.insert(format!("{key}_sustain"), json!(sustain));
        }
    }
    s
}

/// Up to eight steps of an envelope, a rate and a level each, into the settings.
fn envelope(settings: &mut Settings, key: &str, steps: &[Value]) -> Result<(), String> {
    if steps.is_empty() || steps.len() > 8 {
        return Err(format!("{key} has {} steps, not 1 to 8", steps.len()));
    }
    for i in 0..8 {
        let step = steps.get(i).cloned().unwrap_or(json!([50, 0]));
        let [rate, level] = step.as_array().map_or(&[][..], Vec::as_slice) else {
            return Err(format!("{key}: a step is a rate and a level"));
        };
        settings.insert(format!("{key}_r{}", i + 1), rate.clone());
        settings.insert(format!("{key}_l{}", i + 1), level.clone());
    }
    settings.insert(format!("{key}_end"), json!(steps.len()));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_voice_of_settings_says_what_it_changes() {
        let voice = json!({
            "lines": "1 and 1", "l1_first": "Square", "ring": true,
            "l1_level": [[90, 99], [20, 50], [60, 0]], "l1_level_sustain": 2,
        });
        let program = program(&voice).unwrap();
        assert_eq!(program["patch"], "modulated");
        let set = program["set"].as_array().unwrap();
        for has in [
            json!(["CZ", "l1_first", "Square"]),
            json!(["CZ", "l1_level_r2", 20]),
            json!(["CZ", "l1_level_end", 3]),
            json!(["CZ", "l1_level_sustain", 2]),
            json!(["CZ", "l2_level_l1", 99]),
        ] {
            assert!(set.contains(&has), "{has}");
        }
        assert!(!program.contains_key("dynamics"));
        let own = super::program(&json!({"vel_level": 0.5})).unwrap();
        assert_eq!(own["dynamics"], 0);
        for wrong in [
            json!({"l1_wave": []}),
            json!({"l1_wave": [[1]]}),
            json!(7),
            json!("0"),
        ] {
            assert!(super::program(&wrong).is_err(), "{wrong}");
        }
    }
}
