//! A voice of the TB-303: its panel, and a pattern.
//!
//! ```json
//! {"wave": "square", "cutoff": 3, "resonance": 8, "env_mod": 6, "decay": 4, "accent": 7,
//!  "tempo": 128, "pattern": "0 0! 12~ - = 3!~"}
//! ```
//!
//! | key | |
//! |---|---|
//! | `wave` | `saw` (what it is if nothing is said) or `square` |
//! | `cutoff`, `resonance`, `env_mod`, `decay`, `accent` | the knobs, 0 to 10 |
//! | `pattern` | one to sixteen steps with blanks between them: a note in semitones from the key that is held, with `!` for an accent and `~` for a slide into the next; `=` is a tie, `-` a rest |
//! | `tempo`, `triplets` | beats a minute (125), and three steps to a beat in the place of four (false) |
//! | `follows` | whose tempo a pattern has: the song's, beginning with the `key` or standing on the song's `beat`, or `nothing` but its own `tempo` (what it is if nothing is said) |
//!
//! and what is not on the instrument's panel:
//!
//! | key | |
//! |---|---|
//! | `patch` | which patch of `patches.json` it is played by (`panel`: nothing but the instrument) |
//! | `echo` | in the patches with an echo: its time in steps of the pattern |
//! | `moves` | in the patches that move the filter: up to eight positions of it, -1 to 1, a beat each |
//! | `set` | more settings, as a program of a bank has them |

use cubed_dsp::beat::{beats_of, NOTE_VALUES};
use serde_json::{json, Map, Value};

/// The steps of a pattern, at most.
pub(super) const STEPS: usize = 16;
/// The names of the node's `step` options.
const KINDS: [&str; 6] = ["Rest", "Note", "Accent", "Slide", "Accent and slide", "Tie"];

/// A step of a pattern.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Step {
    Note {
        semitones: i32,
        accent: bool,
        slide: bool,
    },
    Tie,
    Rest,
}

/// Where a knob with an audio taper is at a turn of 0 to 1: at 15 % half way.
fn audio(turn: f64) -> f64 {
    if turn < 0.5 {
        0.3 * turn
    } else {
        0.15 + 1.7 * (turn - 0.5)
    }
}

/// The filter with the envelope's voltage at rest, in Hz. The knob adds to a current, and the ends
/// are what the parts of the service notes make of it, set to the 500 Hz with the knob in the middle
/// that the notes have one adjust. (Robin Schmidt measured 314 to 2394 Hz on an instrument.)
fn cutoff_hz(turn: f64) -> f64 {
    292.0 + (2_580.0 - 292.0) * audio(turn)
}

/// Seconds to a tenth: the notes say 200 ms to 2.5 s.
fn decay_seconds(turn: f64) -> f64 {
    0.2 + 2.3 * audio(turn)
}

fn knob(voice: &Map<String, Value>, key: &str, rest: f64) -> Result<f64, String> {
    let Some(value) = voice.get(key) else {
        return Ok(rest / 10.0);
    };
    let turned = value.as_f64().filter(|x| (0.0..=10.0).contains(x));
    let turned = turned.ok_or_else(|| format!("'{key}' is a knob, 0 to 10, not {value}"))?;
    Ok(turned / 10.0)
}

fn number(voice: &Map<String, Value>, key: &str, rest: f64) -> Result<f64, String> {
    match voice.get(key) {
        None => Ok(rest),
        Some(value) => value
            .as_f64()
            .ok_or_else(|| format!("'{key}' is a number, not {value}")),
    }
}

/// The steps that a text says.
pub(super) fn steps(text: &str) -> Result<Vec<Step>, String> {
    let step = |word: &str| match word {
        "-" => Ok(Step::Rest),
        "=" => Ok(Step::Tie),
        _ => {
            let digits = word.trim_end_matches(['!', '~']);
            let marks = &word[digits.len()..];
            let semitones = digits.parse().ok().filter(|n| (-24..=24).contains(n));
            Ok(Step::Note {
                semitones: semitones.ok_or_else(|| format!("'{word}' is no step of a pattern"))?,
                accent: marks.contains('!'),
                slide: marks.contains('~'),
            })
        }
    };
    let steps: Result<Vec<Step>, String> = text.split_whitespace().map(step).collect();
    let steps = steps?;
    if steps.is_empty() || steps.len() > STEPS {
        return Err(format!(
            "a pattern has 1 to {STEPS} steps, not {}",
            steps.len()
        ));
    }
    Ok(steps)
}

/// Steps as [`steps`] reads them.
pub(super) fn text(steps: &[Step]) -> String {
    let word = |step: &Step| match step {
        Step::Rest => "-".to_string(),
        Step::Tie => "=".to_string(),
        Step::Note {
            semitones,
            accent,
            slide,
        } => format!(
            "{semitones}{}{}",
            if *accent { "!" } else { "" },
            if *slide { "~" } else { "" }
        ),
    };
    steps.iter().map(word).collect::<Vec<_>>().join(" ")
}

/// The voice as a program of a bank.
pub(super) fn program(voice: &Value) -> Result<Map<String, Value>, String> {
    const KEYS: [&str; 14] = [
        "wave",
        "cutoff",
        "resonance",
        "env_mod",
        "decay",
        "accent",
        "pattern",
        "tempo",
        "triplets",
        "follows",
        "patch",
        "echo",
        "moves",
        "set",
    ];
    let voice = voice.as_object().ok_or("a voice is an object")?;
    if let Some(key) = voice.keys().find(|key| !KEYS.contains(&key.as_str())) {
        return Err(format!(
            "a voice has no '{key}' (it has: {})",
            KEYS.join(", ")
        ));
    }
    let wave = match voice.get("wave").map(Value::as_str) {
        None | Some(Some("saw")) => 0,
        Some(Some("square")) => 1,
        _ => return Err("'wave' is \"saw\" or \"square\"".into()),
    };
    let mut set = vec![
        json!(["Acid", "wave", wave]),
        json!(["Acid", "cutoff", cutoff_hz(knob(voice, "cutoff", 5.0)?)]),
        json!(["Acid", "resonance", knob(voice, "resonance", 6.0)?]),
        json!(["Acid", "env_mod", audio(knob(voice, "env_mod", 5.0)?)]),
        json!(["Acid", "decay", decay_seconds(knob(voice, "decay", 4.0)?)]),
        json!(["Acid", "accent", knob(voice, "accent", 6.0)?]),
    ];
    let tempo = number(voice, "tempo", 125.0)?;
    let triplets = voice.get("triplets") == Some(&json!(true));
    if !(40.0..=300.0).contains(&tempo) {
        return Err(format!(
            "the tempo is 40 to 300 beats a minute, not {tempo}"
        ));
    }
    // The options of the node's `tempo_sync`.
    let follows = match voice.get("follows").map(Value::as_str) {
        _ if !voice.contains_key("pattern") => 0,
        None | Some(Some("nothing")) => 0,
        Some(Some("key")) => 1,
        Some(Some("beat")) => 2,
        _ => return Err("'follows' is \"key\", \"beat\" or \"nothing\"".into()),
    };
    if let Some(pattern) = voice.get("pattern") {
        let steps = steps(pattern.as_str().ok_or("a pattern is a text")?)?;
        set.push(json!(["Acid", "pattern", true]));
        set.push(json!(["Acid", "tempo", tempo]));
        if follows > 0 {
            set.push(json!(["Acid", "tempo_sync", follows]));
        }
        set.push(json!(["Acid", "steps", steps.len()]));
        set.push(json!(["Acid", "division", i32::from(triplets)]));
        for (i, step) in steps.iter().enumerate() {
            let kind = match step {
                Step::Rest => 0,
                Step::Tie => 5,
                Step::Note { accent, slide, .. } => {
                    1 + usize::from(*accent) + 2 * usize::from(*slide)
                }
            };
            set.push(json!(["Acid", format!("step{}", i + 1), KINDS[kind]]));
            if let Step::Note { semitones, .. } = step {
                set.push(json!(["Acid", format!("note{}", i + 1), semitones]));
            }
        }
    }
    let beat = 60.0 / tempo;
    if voice.contains_key("echo") {
        let steps = number(voice, "echo", 3.0)?;
        let beats = steps / if triplets { 3.0 } else { 4.0 };
        set.push(json!(["tape_delay", "time", 1_000.0 * beats * beat]));
        // It goes with the pattern, if there is a note as long.
        let note = (0..NOTE_VALUES.len()).find(|note| (beats_of(*note) - beats).abs() < 1e-6);
        if let Some(note) = note.filter(|_| follows > 0) {
            set.push(json!(["tape_delay", "tempo_sync", true]));
            set.push(json!(["tape_delay", "division", NOTE_VALUES[note]]));
        }
    }
    if let Some(moves) = voice.get("moves") {
        let moves = moves.as_array().filter(|m| (1..=8).contains(&m.len()));
        let moves = moves.ok_or("'moves' is a list of one to eight numbers")?;
        set.push(json!(["Moves", "count", moves.len()]));
        set.push(json!(["Moves", "rate", 1.0 / beat]));
        if follows > 0 {
            set.push(json!(["Moves", "tempo_sync", true]));
            set.push(json!(["Moves", "division", "1/4"]));
            set.push(json!(["Moves", "restart", follows == 1]));
        }
        for (i, level) in moves.iter().enumerate() {
            set.push(json!(["Moves", format!("level{}", i + 1), level]));
        }
    }
    match voice.get("set") {
        None => {}
        Some(Value::Array(more)) => {
            // They go over what the knobs say.
            let same = |a: &Value, b: &Value| (&a[0], &a[1]) == (&b[0], &b[1]);
            set.retain(|knob| !more.iter().any(|m| same(m, knob)));
            set.extend(more.iter().cloned());
        }
        Some(_) => return Err("'set' is a list".into()),
    }
    let patch = voice.get("patch").cloned().unwrap_or(json!("panel"));
    let program = json!({
        "patch": patch,
        "set": set,
        // One voice, whose slides and accents are the node's own.
        "mono": true,
        "legato": true,
        "polyphony": 1,
        "dynamics": 0,
        // (The wheel turns the envelope's depth.)
        "vibrato": { "wheel": 0 },
    });
    match program {
        Value::Object(program) => Ok(program),
        _ => unreachable!("an object was written"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_echo_of_a_pattern_is_a_note() {
        let division = |voice: Value| {
            let program = program(&voice).unwrap();
            let set = program["set"].as_array().unwrap();
            let of = |key: &str| set.iter().find(|s| s[1] == key && s[0] == "tape_delay");
            of("tempo_sync").map(|_| of("division").unwrap()[2].clone())
        };
        let pattern = |echo: f64, triplets: bool| json!({"pattern": "0 0", "follows": "key", "echo": echo, "triplets": triplets});
        assert_eq!(division(pattern(3.0, false)), Some(json!("1/8 dotted")));
        assert_eq!(division(pattern(2.0, true)), Some(json!("1/4 triplet")));
        // Five steps are no note, and what plays its keys has a time of its own.
        assert_eq!(division(pattern(5.0, false)), None);
        assert_eq!(division(json!({"pattern": "0 0", "echo": 3.0})), None);
        assert_eq!(division(json!({"echo": 3.0})), None);
    }

    /// What was written down before a pattern could follow a song has its own tempo.
    #[test]
    fn a_pattern_that_says_nothing_keeps_its_tempo() {
        let voice = json!({"pattern": "0 0", "tempo": 90, "echo": 3.0, "moves": [0, 1]});
        let program = program(&voice).unwrap();
        let set = program["set"].as_array().unwrap();
        assert!(set.iter().all(|s| s[1] != "tempo_sync"), "{set:?}");
    }

    #[test]
    fn a_pattern_is_read_as_it_is_written() {
        let all = "0 -5! 12~ 24!~ = -";
        assert_eq!(text(&steps(all).unwrap()), all);
        for wrong in [
            "",
            "x",
            "25",
            "0?",
            "!",
            "0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0",
        ] {
            assert!(steps(wrong).is_err(), "{wrong}");
        }
    }

    #[test]
    fn the_knobs_reach_what_the_service_notes_say() {
        assert_eq!((decay_seconds(0.0), decay_seconds(1.0)), (0.2, 2.5));
        // In the middle, without an envelope, the filter is to stand at 500 Hz: the envelope's
        // voltage at rest is 0.3 octaves under where the knob is.
        let middle = cutoff_hz(0.5) / 2f64.powf(0.29);
        assert!((400.0..667.0).contains(&middle), "{middle}");
    }

    #[test]
    fn a_wrong_voice_is_refused() {
        for wrong in [
            json!("saw"),
            json!({"wave": "sine"}),
            json!({"cutoff": 11}),
            json!({"cutof": 1}),
            json!({"pattern": 3}),
            json!({"tempo": 10}),
            json!({"moves": []}),
            json!({"pattern": "0", "follows": "me"}),
            json!({"set": 1}),
        ] {
            assert!(program(&wrong).is_err(), "{wrong}");
        }
    }
}
