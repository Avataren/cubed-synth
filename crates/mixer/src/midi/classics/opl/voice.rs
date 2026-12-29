//! What a voice is in settings of the node `opl` (the table in `mod.rs` says how it is written).

use serde_json::{json, Map, Value};

use super::super::bytes;

pub(super) type Settings = Map<String, Value>;

/// The registers of two operators and what joins them, in the order in which nearly every file has
/// them: of the modulator and the carrier in turn 0x20 (flags and multiple), 0x40 (key scaling and
/// attenuation), 0x60 (attack, decay), 0x80 (sustain, release) and 0xE0 (wave), then 0xC0 (feedback,
/// connection, and on an OPL3 the sides).
pub(super) type Registers = [u8; 11];

/// Rows the node's table has.
pub(super) const ROWS: usize = 16;
/// The longest a row stands, in steps.
pub(super) const LONGEST: u32 = 127;

/// The settings a voice names; what it leaves out is as the node has it.
pub(super) fn settings(voice: &Value) -> Result<Settings, String> {
    let mut set = Settings::new();
    // First what is said of the whole, then what changes a part of it.
    let all = match voice {
        Value::Object(own) => own.get("registers"),
        other => Some(other),
    };
    if let Some(all) = all {
        registers(&mut set, all)?;
    }
    for (key, value) in voice.as_object().into_iter().flatten() {
        match key.as_str() {
            "registers" | "place" => {}
            "op1" | "op2" | "op3" | "op4" => operator(&mut set, key, value)?,
            "table" => table(&mut set, value)?,
            _ => _ = set.insert(key.clone(), value.clone()),
        }
    }
    // A voice of four operators says so by having them.
    if !set.contains_key("mode") && set.contains_key("op4_level") {
        set.insert("mode".into(), json!(1));
    }
    if set.contains_key("beat_steps") && !set.contains_key("tempo_sync") {
        set.insert("tempo_sync".into(), json!(true));
    }
    Ok(set)
}

/// Eleven or twenty-two bytes in hexadecimal.
fn registers(set: &mut Settings, text: &Value) -> Result<(), String> {
    let all = bytes(text)?;
    let (pairs, []) = all.as_chunks::<11>() else {
        return Err(format!("{} registers, not 11 or 22", all.len()));
    };
    match pairs {
        [one] => pair(set, one, 0),
        [one, two] => {
            pair(set, one, 0);
            pair(set, two, 1);
        }
        _ => return Err(format!("{} registers, not 11 or 22", all.len())),
    }
    Ok(())
}

/// The settings of the first two operators, or of the second two.
fn pair(set: &mut Settings, r: &Registers, which: usize) {
    for i in 0..2 {
        let op = format!("op{}", 2 * which + i + 1);
        let mut put = |key: &str, value: Value| _ = set.insert(format!("{op}_{key}"), value);
        let flags = r[i];
        put("tremolo", json!(flags & 0x80 != 0));
        put("vibrato", json!(flags & 0x40 != 0));
        put("hold", json!(flags & 0x20 != 0));
        put("ksr", json!(flags & 0x10 != 0));
        put("mult", json!(flags & 15));
        put("ksl", json!(r[2 + i] >> 6));
        put("level", json!(63 - (r[2 + i] & 63)));
        put("attack", json!(r[4 + i] >> 4));
        put("decay", json!(r[4 + i] & 15));
        put("sustain", json!(15 - (r[6 + i] >> 4)));
        put("release", json!(r[6 + i] & 15));
        put("wave", json!(r[8 + i] & 7));
    }
    let end = ["", "2"][which];
    set.insert(format!("feedback{end}"), json!(r[10] >> 1 & 7));
    set.insert(format!("connection{end}"), json!(r[10] & 1));
}

/// An operator as an object: `mult`, `level`, `env`, `wave`, `ksl`, `ksr`, `hold`, `tremolo`,
/// `vibrato`.
fn operator(set: &mut Settings, name: &str, op: &Value) -> Result<(), String> {
    let op = op
        .as_object()
        .ok_or_else(|| format!("{name} is an object"))?;
    let mut put = |key: &str, value: Value| _ = set.insert(format!("{name}_{key}"), value);
    for (key, rest) in [
        ("mult", json!(1)),
        ("level", json!(63)),
        ("wave", json!(0)),
        ("ksl", json!(0)),
        ("ksr", json!(false)),
        ("hold", json!(true)),
        ("tremolo", json!(false)),
        ("vibrato", json!(false)),
    ] {
        put(key, op.get(key).cloned().unwrap_or(rest));
    }
    let env = op.get("env").and_then(Value::as_array).map(Vec::as_slice);
    let Some([attack, decay, sustain, release]) = env else {
        let four = "attack, decay, sustain and release";
        return Err(format!("{name}: 'env' is a list of {four}"));
    };
    for (key, value) in [
        ("attack", attack),
        ("decay", decay),
        ("sustain", sustain),
        ("release", release),
    ] {
        put(key, value.clone());
    }
    let known = [
        "mult", "level", "wave", "ksl", "ksr", "hold", "tremolo", "vibrato", "env",
    ];
    match op.keys().find(|key| !known.contains(&key.as_str())) {
        Some(key) => Err(format!("{name} has no '{key}'")),
        None => Ok(()),
    }
}

/// The rows of the table: `[note, steps, modulation]`, the last two if they are not 1 and 0.
fn table(set: &mut Settings, rows: &Value) -> Result<(), String> {
    let rows = rows.as_array().ok_or("'table' is a list of rows")?;
    if rows.len() > ROWS {
        return Err(format!("a table has at most {ROWS} rows"));
    }
    set.insert("rows".into(), json!(rows.len()));
    for (i, row) in rows.iter().enumerate() {
        let wrong = || format!("row {}: a note, its steps and the modulation", i + 1);
        let row = row.as_array().filter(|r| (1..=3).contains(&r.len()));
        let row = row.ok_or_else(wrong)?;
        let (note, meant) = match &row[0] {
            Value::Null => (json!(0), 2),
            Value::String(key) => (json!(fixed(key).ok_or_else(wrong)?), 1),
            note => (note.clone(), 0),
        };
        let mut put = |key: &str, value: Value| _ = set.insert(format!("a{}_{key}", i + 1), value);
        put("note", note);
        put("as", json!(meant));
        put("steps", row.get(1).cloned().unwrap_or(json!(1)));
        put("mod", row.get(2).cloned().unwrap_or(json!(0)));
    }
    Ok(())
}

/// "C-4" or "C#4" as a row of the table counts: 0 is C-0, sixteen hertz.
fn fixed(key: &str) -> Option<usize> {
    const NAMES: [&str; 12] = [
        "C-", "C#", "D-", "D#", "E-", "F-", "F#", "G-", "G#", "A-", "A#", "B-",
    ];
    let (name, octave) = key.split_at_checked(2)?;
    let note = NAMES.iter().position(|n| *n == name)?;
    let octave: usize = octave.parse().ok().filter(|o| *o < 8)?;
    Some(12 * octave + note)
}

/// Semitones as the node's octaves and semitones, and what of it is out of their reach left out.
pub(super) fn transposed(set: &mut Settings, semitones: i32) {
    let semitones = semitones.clamp(-5 * 12 - 11, 5 * 12 + 11);
    let (octaves, rest) = (semitones / 12, semitones % 12);
    for (key, value) in [("detune_oct", octaves), ("detune_semi", rest)] {
        if value != 0 {
            set.insert(key.into(), json!(value));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cubed_dsp::catalog::ParamKind;
    use cubed_dsp::modules;

    fn is(set: &Settings, key: &str, value: Value) {
        assert_eq!(set.get(key), Some(&value), "{key}");
    }

    /// The same voice in registers and in words. (A plain bass that was made up here.)
    #[test]
    fn a_voice_in_registers_is_the_one_in_words() {
        let words = json!({
            "op1": {"mult": 1, "level": 46, "env": [15, 3, 11, 6], "wave": 1, "ksl": 2, "hold": false, "ksr": true},
            "op2": {"mult": 2, "env": [13, 4, 12, 8], "tremolo": true, "vibrato": true},
            "feedback": 6, "connection": 0,
        });
        let (words, registers) = (
            settings(&words).unwrap(),
            settings(&json!("11e2 9100 f3d4 4638 0100 0c")).unwrap(),
        );
        assert_eq!(registers.len(), 26);
        for (key, value) in &registers {
            is(&words, key, value.clone());
        }
        assert_eq!(words.len(), registers.len());
    }

    #[test]
    fn four_operators_are_twice_eleven_registers() {
        let hex = "2121 1000 f2f2 0407 0000 0e  2222 1000 f2f2 0407 0301 01";
        let set = settings(&json!(hex)).unwrap();
        for (key, value) in [
            ("mode", json!(1)),
            ("feedback", json!(7)),
            ("connection2", json!(1)),
            ("op4_mult", json!(2)),
            ("op3_wave", json!(3)),
        ] {
            is(&set, key, value);
        }
        let double = settings(&json!({"registers": hex, "mode": 2, "second_cents": 7})).unwrap();
        is(&double, "mode", json!(2));
        is(&double, "second_cents", json!(7));
        // What is said beside the registers goes over them.
        let other = settings(&json!({"registers": hex, "op4_wave": 6, "feedback": 0})).unwrap();
        is(&other, "op4_wave", json!(6));
        is(&other, "feedback", json!(0));
    }

    #[test]
    fn a_table_is_a_list_of_rows() {
        let voice = json!({"table": [[0], ["C#4", 3], [null, 2, -9]], "loop": 1, "beat_steps": 8});
        let set = settings(&voice).unwrap();
        for (key, value) in [
            ("rows", json!(3)),
            ("a1_steps", json!(1)),
            ("a2_note", json!(49)),
            ("a2_as", json!(1)),
            ("a3_as", json!(2)),
            ("a3_mod", json!(-9)),
            ("tempo_sync", json!(true)),
        ] {
            is(&set, key, value);
        }
    }

    #[test]
    fn what_is_no_voice_says_so() {
        for (voice, why) in [
            (json!(7), "hexadecimal"),
            (json!("21"), "1 registers"),
            (json!(["00", "00"]), "hexadecimal"),
            (json!("00".repeat(33)), "33 registers"),
            (json!({"op1": 3}), "object"),
            (json!({"op1": {"env": [1, 2, 3]}}), "'env'"),
            (json!({"op1": {"env": [1, 2, 3, 4], "tl": 3}}), "no 'tl'"),
            (json!({"table": [[1, 2, 3, 4]]}), "row 1"),
            (json!({"table": [["H-4"]]}), "row 1"),
            (json!({"table": vec![[0]; 17]}), "at most 16"),
        ] {
            let e = settings(&voice).unwrap_err();
            assert!(e.contains(why), "{voice}: {e}");
        }
    }

    /// Every key that is made here is one of the node's, and within its bounds for any registers.
    #[test]
    fn any_registers_are_settings_of_the_node() {
        let spec = modules::spec_of("opl").unwrap();
        for byte in 0..=255u8 {
            let mut voice =
                json!({"registers": format!("{byte:02x}").repeat(22), "table": [["B-7", 9]]});
            transposed(voice.as_object_mut().unwrap(), byte as i32 - 128);
            for (key, value) in settings(&voice).unwrap() {
                let param = spec.params.iter().find(|p| p.key == key);
                let param = param.unwrap_or_else(|| panic!("no '{key}'"));
                match param.kind {
                    ParamKind::Bool => assert!(value.is_boolean(), "{key}"),
                    ParamKind::Enum => {
                        assert!(
                            (value.as_u64().unwrap() as usize) < param.options.len(),
                            "{key}"
                        )
                    }
                    _ => {
                        let x = value.as_f64().unwrap();
                        assert!((param.min..=param.max).contains(&x), "{key}: {x}");
                    }
                }
            }
        }
    }
}
