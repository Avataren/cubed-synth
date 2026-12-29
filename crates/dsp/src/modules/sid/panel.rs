//! The settings: those of the instrument, and the rows of its three tables.

use crate::catalog::ParamSpec;
use crate::traits::PortId;

pub const CHIP: usize = 1;
pub const FRAMES: usize = 2;
pub const TEMPO_SYNC: usize = 3;
pub const BEAT_FRAMES: usize = 4;
pub const ATTACK: usize = 5;
pub const DECAY: usize = 6;
pub const SUSTAIN: usize = 7;
pub const RELEASE: usize = 8;
pub const FIRST: usize = 9;
pub const RESTART: usize = 10;
pub const VOLUME: usize = 11;
pub const PULSE: usize = 12;
pub const FILTER: usize = 13;
pub const CUTOFF: usize = 14;
pub const RESONANCE: usize = 15;
pub const FILTERED: usize = 16;
pub const TRACKING: usize = 17;
pub const VEL_LEVEL: usize = 18;
pub const VEL_CUTOFF: usize = 19;
pub const VIBRATO_DEPTH: usize = 20;
pub const VIBRATO_BY: usize = 21;
pub const VIBRATO_FRAMES: usize = 22;
pub const VIBRATO_DELAY: usize = 23;
pub const FIRST_ON: usize = 24;
/// The second oscillator's five settings, then the third's.
pub const OSC2: usize = 25;
pub const OSC3: usize = OSC2 + PER_OSC;
/// What an oscillator does, semitones, register steps, waveform, pulse width.
pub const PER_OSC: usize = 5;
pub const PITCH_STEPS: usize = OSC3 + PER_OSC;
pub const INPUT: usize = PITCH_STEPS + 1;
pub const OCT: usize = INPUT + 1;
pub const SEMI: usize = OCT + 1;
pub const CENTS: usize = SEMI + 1;
pub const GAIN: usize = CENTS + 1;
/// How many rows each table has, and the row it goes back to after the last (0: it stays there).
pub const WAVE_ROWS: usize = GAIN + 1;
pub const WAVE_LOOP: usize = WAVE_ROWS + 1;
pub const PULSE_ROWS: usize = WAVE_LOOP + 1;
pub const PULSE_LOOP: usize = PULSE_ROWS + 1;
pub const FILTER_ROWS: usize = PULSE_LOOP + 1;
pub const FILTER_LOOP: usize = FILTER_ROWS + 1;
const OWN: usize = FILTER_LOOP + 1;
/// The first row of the wave table: per row the waveform, the note, how the note is meant, the
/// frames it stands and the slide.
pub const WAVE_TABLE: usize = OWN;
pub const PER_WAVE_ROW: usize = 5;
pub const WAVE_MOST: usize = 24;
/// The pulse table: per row where the width goes and in how many frames. The filter's is alike.
pub const PULSE_TABLE: usize = WAVE_TABLE + WAVE_MOST * PER_WAVE_ROW;
pub const FILTER_TABLE: usize = PULSE_TABLE + SWEEP_MOST * PER_SWEEP_ROW;
pub const PER_SWEEP_ROW: usize = 2;
pub const SWEEP_MOST: usize = 8;
pub const PARAMS_LEN: usize = FILTER_TABLE + SWEEP_MOST * PER_SWEEP_ROW;

const CHIPS: &[&str] = &[
    "6581",
    "8580",
    "6581 R2",
    "6581 R4",
    "6581 R4AR",
    "6581, GoatTracker's",
];
const RATES: &[&str] = &["50 (PAL)", "60 (NTSC)", "100", "150", "200", "300", "400"];
/// As the bits of the mode register: low 1, band 2, high 4.
const FILTERS: &[&str] = &[
    "Off",
    "Low",
    "Band",
    "Low and band",
    "High",
    "Notch",
    "Band and high",
    "All",
];
const FILTERED_ONES: &[&str] = &["All", "The first", "Second and third"];
const RESTARTS: &[&str] = &["From nothing", "As the chip does", "Hard restart"];
const ROLES: &[&str] = &[
    "Off",
    "The first one's steps",
    "Its own wave",
    "Only modulates",
];
/// How the note of a row is meant.
const NOTES: &[&str] = &["From the key", "Fixed", "As before"];

/// The control byte: 16 triangle, 32 saw, 64 pulse, 128 noise, with 1 gate, 2 sync, 4 ring, 8 test.
const fn control(key: &'static str, label: &'static str, default: f64) -> ParamSpec {
    ParamSpec::int(key, label, 0.0, 255.0, default)
}

#[rustfmt::skip]
macro_rules! oscillator {
    ($n:literal, $name:literal, $wave:expr) => {
        [
            ParamSpec::enumeration(concat!("osc", $n), concat!($name, " oscillator"), ROLES, 0),
            ParamSpec::int(concat!("osc", $n, "_semi"), concat!($name, " semitones"), -48.0, 48.0, 0.0).unit("st"),
            ParamSpec::int(concat!("osc", $n, "_steps"), concat!($name, " fine, in the chip's steps"), -255.0, 255.0, 0.0),
            control(concat!("osc", $n, "_wave"), concat!($name, " wave"), $wave),
            ParamSpec::int(concat!("osc", $n, "_pulse"), concat!($name, " pulse width beside the first"), -4095.0, 4095.0, 0.0),
        ]
    };
}

#[rustfmt::skip]
macro_rules! wave_rows {
    ($($n:literal)*) => {
        [$([
            control(concat!("w", $n, "_wave"), concat!("Row ", $n, " wave"), if $n == 1 { 65.0 } else { 0.0 }),
            ParamSpec::int(concat!("w", $n, "_note"), concat!("Row ", $n, " note"), -48.0, 95.0, 0.0).unit("st"),
            ParamSpec::enumeration(concat!("w", $n, "_as"), concat!("Row ", $n, " note is"), NOTES, 0),
            ParamSpec::int(concat!("w", $n, "_frames"), concat!("Row ", $n, " frames"), 1.0, 127.0, 1.0),
            ParamSpec::int(concat!("w", $n, "_slide"), concat!("Row ", $n, " slide a frame"), -32767.0, 32767.0, 0.0),
        ]),*]
    };
}

#[rustfmt::skip]
macro_rules! sweep_rows {
    ($key:literal, $name:literal, $most:literal, $($n:literal)*) => {
        [$([
            ParamSpec::int(concat!($key, $n, "_to"), concat!($name, " row ", $n, " goes to"), -$most, $most, 0.0),
            ParamSpec::int(concat!($key, $n, "_frames"), concat!($name, " row ", $n, " frames"), 0.0, 255.0, 0.0),
        ]),*]
    };
}

const fn nibble(key: &'static str, label: &'static str, default: f64) -> ParamSpec {
    ParamSpec::int(key, label, 0.0, 15.0, default)
}

const BEFORE_OSC: [ParamSpec; OSC2] = [
    ParamSpec::boolean("active", "Active", true),
    ParamSpec::enumeration("chip", "Chip", CHIPS, 0),
    ParamSpec::enumeration("frames", "Frames a second", RATES, 0),
    ParamSpec::boolean("tempo_sync", "Frames from the song's tempo", false),
    ParamSpec::int("beat_frames", "Frames a beat", 1.0, 192.0, 24.0),
    nibble("attack", "Attack", 0.0),
    nibble("decay", "Decay", 9.0),
    nibble("sustain", "Sustain", 10.0),
    nibble("release", "Release", 5.0),
    control("first", "First frame's wave", 0.0),
    ParamSpec::enumeration("restart", "A new note begins", RESTARTS, 0),
    nibble("volume", "Volume", 15.0),
    ParamSpec::float("pulse", "Pulse width", 0.0, 4095.0, 2048.0).modulated_by(PortId::ParamMod1),
    ParamSpec::enumeration("filter", "Filter", FILTERS, 0),
    ParamSpec::float("cutoff", "Cutoff", 0.0, 2047.0, 1024.0).modulated_by(PortId::CutoffMod),
    ParamSpec::float("resonance", "Resonance", 0.0, 15.0, 8.0).modulated_by(PortId::ResonanceMod),
    ParamSpec::enumeration("filtered", "Through the filter", FILTERED_ONES, 0),
    ParamSpec::float("tracking", "Cutoff follows the key", 0.0, 1.0, 0.0),
    ParamSpec::float("velocity", "Velocity to level", 0.0, 1.0, 0.5),
    ParamSpec::float("vel_cutoff", "Velocity to cutoff", 0.0, 1.0, 0.0),
    ParamSpec::float("vibrato", "Vibrato depth", 0.0, 255.0, 0.0).modulated_by(PortId::ParamMod3),
    ParamSpec::enumeration(
        "vibrato_by",
        "Vibrato in",
        &["Cents", "The chip's steps"],
        0,
    ),
    ParamSpec::int("vibrato_frames", "Vibrato frames each way", 1.0, 127.0, 4.0),
    ParamSpec::int("vibrato_delay", "Vibrato after frames", 0.0, 255.0, 16.0),
    ParamSpec::boolean("osc1", "First oscillator is heard", true),
];

const SECOND: [ParamSpec; PER_OSC] = oscillator!("2", "Second", 65.0);
const THIRD: [ParamSpec; PER_OSC] = oscillator!("3", "Third", 65.0);

const AFTER_OSC: [ParamSpec; OWN - PITCH_STEPS] = [
    ParamSpec::boolean("pitch_steps", "Pitch moves with the frames", true),
    ParamSpec::float("input", "Sound from outside", 0.0, 2.0, 1.0),
    ParamSpec::int("detune_oct", "Octave", -5.0, 5.0, 0.0),
    ParamSpec::int("detune_semi", "Semitones", -12.0, 12.0, 0.0).unit("st"),
    ParamSpec::float("detune_cents", "Fine tune", -100.0, 100.0, 0.0)
        .unit("cents")
        .step(1.0),
    ParamSpec::float("gain", "Gain", 0.0, 2.0, 0.5).modulated_by(PortId::GainMod),
    ParamSpec::int(
        "wave_rows",
        "Rows of the wave table",
        1.0,
        WAVE_MOST as f64,
        1.0,
    ),
    ParamSpec::int(
        "wave_loop",
        "Wave table goes back to row",
        0.0,
        WAVE_MOST as f64,
        0.0,
    ),
    ParamSpec::int(
        "pulse_rows",
        "Rows of the pulse table",
        0.0,
        SWEEP_MOST as f64,
        0.0,
    ),
    ParamSpec::int(
        "pulse_loop",
        "Pulse table goes back to row",
        0.0,
        SWEEP_MOST as f64,
        0.0,
    ),
    ParamSpec::int(
        "filter_rows",
        "Rows of the filter table",
        0.0,
        SWEEP_MOST as f64,
        0.0,
    ),
    ParamSpec::int(
        "filter_loop",
        "Filter table goes back to row",
        0.0,
        SWEEP_MOST as f64,
        0.0,
    ),
];

#[rustfmt::skip]
const WAVES: [[ParamSpec; PER_WAVE_ROW]; WAVE_MOST] =
    wave_rows!(1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20 21 22 23 24);
const PULSES: [[ParamSpec; PER_SWEEP_ROW]; SWEEP_MOST] =
    sweep_rows!("p", "Pulse", 4095.0, 1 2 3 4 5 6 7 8);
const CUTOFFS: [[ParamSpec; PER_SWEEP_ROW]; SWEEP_MOST] =
    sweep_rows!("f", "Filter", 2047.0, 1 2 3 4 5 6 7 8);

/// All of them in one list.
pub static PARAMS: [ParamSpec; PARAMS_LEN] = {
    let mut all = [BEFORE_OSC[0]; PARAMS_LEN];
    let mut i = 0;
    while i < PARAMS_LEN {
        all[i] = if i < OSC2 {
            BEFORE_OSC[i]
        } else if i < OSC3 {
            SECOND[i - OSC2]
        } else if i < PITCH_STEPS {
            THIRD[i - OSC3]
        } else if i < OWN {
            AFTER_OSC[i - PITCH_STEPS]
        } else if i < PULSE_TABLE {
            let i = i - WAVE_TABLE;
            WAVES[i / PER_WAVE_ROW][i % PER_WAVE_ROW]
        } else if i < FILTER_TABLE {
            let i = i - PULSE_TABLE;
            PULSES[i / PER_SWEEP_ROW][i % PER_SWEEP_ROW]
        } else {
            let i = i - FILTER_TABLE;
            CUTOFFS[i / PER_SWEEP_ROW][i % PER_SWEEP_ROW]
        };
        i += 1;
    }
    all
};
