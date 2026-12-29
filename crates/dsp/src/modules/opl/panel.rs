//! The settings: the voice's, those of each operator, the rows of its table, and what came later.

use crate::catalog::ParamSpec;
use crate::traits::PortId;

pub const CHIP: usize = 1;
pub const MODE: usize = 2;
pub const FEEDBACK: usize = 3;
pub const CONNECTION: usize = 4;
pub const FEEDBACK2: usize = 5;
pub const CONNECTION2: usize = 6;
pub const SECOND_SEMI: usize = 7;
pub const SECOND_CENTS: usize = 8;
pub const DEEP_TREMOLO: usize = 9;
pub const DEEP_VIBRATO: usize = 10;
pub const DRUM: usize = 11;
pub const FIXED_NOTE: usize = 12;
pub const PAN: usize = 13;
pub const PAN2: usize = 14;
pub const MODULATION: usize = 15;
pub const VEL_LEVEL: usize = 16;
pub const VEL_MOD: usize = 17;
pub const VIBRATO_DEPTH: usize = 18;
pub const VIBRATO_RATE: usize = 19;
pub const VIBRATO_DELAY: usize = 20;
pub const OCT: usize = 21;
pub const SEMI: usize = 22;
pub const CENTS: usize = 23;
pub const GAIN: usize = 24;
pub const STEP_RATE: usize = 25;
pub const TEMPO_SYNC: usize = 26;
pub const BEAT_STEPS: usize = 27;
pub const ROWS: usize = 28;
pub const LOOP: usize = 29;
/// Operator 1's first setting; then 2, 3 and 4.
pub const OPERATORS: usize = 30;
pub const PER_OPERATOR: usize = 12;
/// The table: per row the note, how it is meant, its steps, and how much more is modulated.
pub const TABLE: usize = OPERATORS + 4 * PER_OPERATOR;
pub const PER_ROW: usize = 4;
pub const ROWS_MOST: usize = 16;
/// Register 0x08, bit 6: which bit of the F-number tells the two halves of an octave apart where the
/// envelopes get faster up the keys.
pub const NOTE_SELECT: usize = TABLE + ROWS_MOST * PER_ROW;
pub const PARAMS_LEN: usize = NOTE_SELECT + 1;

const CHIPS: &[&str] = &["OPL3", "OPL2"];
const MODES: &[&str] = &["2 operators", "4 operators", "Two voices of 2"];
const CONNECTIONS: &[&str] = &["One bends the other", "Both are heard"];
const DRUMS: &[&str] = &["None", "Bass drum", "Snare drum", "Tom", "Cymbal", "Hi-hat"];
const PANS: &[&str] = &["Both sides", "Left", "Right"];
/// As the register has them: 1 is steeper than 2.
const KEY_LEVELS: &[&str] = &[
    "None",
    "3 dB an octave",
    "1.5 dB an octave",
    "6 dB an octave",
];
const WAVES: &[&str] = &[
    "Sine",
    "Half sine",
    "Sine, all up",
    "Quarter sines",
    "Sine, every other",
    "All up, every other",
    "Square",
    "Bent saw",
];
/// How the note of a row is meant.
const NOTES: &[&str] = &["From the key", "Fixed", "As before"];

const fn nibble(key: &'static str, label: &'static str, default: f64) -> ParamSpec {
    ParamSpec::int(key, label, 0.0, 15.0, default)
}

#[rustfmt::skip]
macro_rules! operator {
    ($n:literal, $level:expr, $decay:expr, $sustain:expr) => {
        [
            ParamSpec::boolean(concat!("op", $n, "_tremolo"), concat!("Operator ", $n, " tremolo"), false),
            ParamSpec::boolean(concat!("op", $n, "_vibrato"), concat!("Operator ", $n, " vibrato"), false),
            ParamSpec::boolean(concat!("op", $n, "_hold"), concat!("Operator ", $n, " holds"), true),
            ParamSpec::boolean(concat!("op", $n, "_ksr"), concat!("Operator ", $n, " faster up the keys"), false),
            nibble(concat!("op", $n, "_mult"), concat!("Operator ", $n, " multiple"), 1.0),
            ParamSpec::enumeration(concat!("op", $n, "_ksl"), concat!("Operator ", $n, " softer up the keys"), KEY_LEVELS, 0),
            ParamSpec::int(concat!("op", $n, "_level"), concat!("Operator ", $n, " level"), 0.0, 63.0, $level),
            nibble(concat!("op", $n, "_attack"), concat!("Operator ", $n, " attack"), 15.0),
            nibble(concat!("op", $n, "_decay"), concat!("Operator ", $n, " decay"), $decay),
            nibble(concat!("op", $n, "_sustain"), concat!("Operator ", $n, " sustain"), $sustain),
            nibble(concat!("op", $n, "_release"), concat!("Operator ", $n, " release"), 7.0),
            ParamSpec::enumeration(concat!("op", $n, "_wave"), concat!("Operator ", $n, " wave"), WAVES, 0),
        ]
    };
}

#[rustfmt::skip]
macro_rules! rows {
    ($($n:literal)*) => {
        [$([
            ParamSpec::int(concat!("a", $n, "_note"), concat!("Row ", $n, " note"), -48.0, 95.0, 0.0).unit("st"),
            ParamSpec::enumeration(concat!("a", $n, "_as"), concat!("Row ", $n, " note is"), NOTES, 0),
            ParamSpec::int(concat!("a", $n, "_steps"), concat!("Row ", $n, " steps"), 1.0, 127.0, 1.0),
            ParamSpec::int(concat!("a", $n, "_mod"), concat!("Row ", $n, " modulation"), -63.0, 63.0, 0.0),
        ]),*]
    };
}

const OWN: [ParamSpec; OPERATORS] = [
    ParamSpec::boolean("active", "Active", true),
    ParamSpec::enumeration("chip", "Chip", CHIPS, 0),
    ParamSpec::enumeration("mode", "Voice", MODES, 0),
    ParamSpec::float("feedback", "Feedback", 0.0, 7.0, 0.0).modulated_by(PortId::FeedbackMod),
    ParamSpec::enumeration("connection", "Operators 1 and 2", CONNECTIONS, 0),
    ParamSpec::float("feedback2", "Second feedback", 0.0, 7.0, 0.0),
    ParamSpec::enumeration("connection2", "Operators 3 and 4", CONNECTIONS, 0),
    ParamSpec::int("second_semi", "Second voice semitones", -48.0, 48.0, 0.0).unit("st"),
    ParamSpec::float("second_cents", "Second voice cents", -100.0, 100.0, 0.0)
        .unit("cents")
        .modulated_by(PortId::ParamMod2),
    ParamSpec::boolean("deep_tremolo", "Deep tremolo", false),
    ParamSpec::boolean("deep_vibrato", "Deep vibrato", false),
    ParamSpec::enumeration("drum", "The chip's drum", DRUMS, 0),
    ParamSpec::int("fixed_note", "Same note for every key", -1.0, 127.0, -1.0),
    ParamSpec::enumeration("pan", "Side", PANS, 0),
    ParamSpec::enumeration("pan2", "Second voice's side", PANS, 0),
    ParamSpec::float("modulation", "Modulation", -63.0, 63.0, 0.0).modulated_by(PortId::ParamMod1),
    ParamSpec::float("velocity", "Velocity to level", 0.0, 1.0, 0.5),
    ParamSpec::float("vel_mod", "Velocity to modulation", 0.0, 1.0, 0.0),
    ParamSpec::float("vibrato", "Vibrato depth", 0.0, 200.0, 0.0)
        .unit("cents")
        .modulated_by(PortId::ParamMod3),
    ParamSpec::float("vibrato_rate", "Vibrato rate", 0.1, 20.0, 6.0)
        .unit("Hz")
        .log(),
    ParamSpec::float("vibrato_delay", "Vibrato delay", 0.0, 5.0, 0.3).unit("s"),
    ParamSpec::int("detune_oct", "Octave", -5.0, 5.0, 0.0),
    ParamSpec::int("detune_semi", "Semitones", -12.0, 12.0, 0.0).unit("st"),
    ParamSpec::float("detune_cents", "Fine tune", -100.0, 100.0, 0.0)
        .unit("cents")
        .step(1.0),
    ParamSpec::float("gain", "Gain", 0.0, 2.0, 0.5).modulated_by(PortId::GainMod),
    ParamSpec::float("step_rate", "Steps a second", 1.0, 400.0, 50.0)
        .unit("Hz")
        .log(),
    ParamSpec::boolean("tempo_sync", "Steps from the song's tempo", false),
    ParamSpec::int("beat_steps", "Steps a beat", 1.0, 192.0, 24.0),
    ParamSpec::int("rows", "Rows of the table", 0.0, ROWS_MOST as f64, 0.0),
    ParamSpec::int("loop", "Table goes back to row", 0.0, ROWS_MOST as f64, 0.0),
];

const EACH: [[ParamSpec; PER_OPERATOR]; 4] = [
    operator!("1", 40.0, 4.0, 10.0),
    operator!("2", 63.0, 4.0, 12.0),
    operator!("3", 40.0, 4.0, 10.0),
    operator!("4", 63.0, 4.0, 12.0),
];

const STEPS: [[ParamSpec; PER_ROW]; ROWS_MOST] = rows!(1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16);

/// Behind the table, so that no other setting has moved.
const LATER: [ParamSpec; PARAMS_LEN - NOTE_SELECT] = [ParamSpec::boolean(
    "note_select",
    "Keyboard split as in Adlib Tracker II",
    false,
)];

/// All of them in one list.
pub static PARAMS: [ParamSpec; PARAMS_LEN] = {
    let mut all = [OWN[0]; PARAMS_LEN];
    let mut i = 0;
    while i < PARAMS_LEN {
        all[i] = if i < OPERATORS {
            OWN[i]
        } else if i < TABLE {
            let i = i - OPERATORS;
            EACH[i / PER_OPERATOR][i % PER_OPERATOR]
        } else if i < NOTE_SELECT {
            let i = i - TABLE;
            STEPS[i / PER_ROW][i % PER_ROW]
        } else {
            LATER[i - NOTE_SELECT]
        };
        i += 1;
    }
    all
};
