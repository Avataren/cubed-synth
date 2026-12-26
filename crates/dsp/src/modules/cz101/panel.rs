//! The settings: the node's own, and those of each line, in the numbers of the instrument's panel.

use super::steps::{self, Steps};
use super::waves::{self, Tone};
use crate::catalog::ParamSpec;
use crate::traits::PortId;

pub const LINES: usize = 1;
pub const SECOND_SEMI: usize = 2;
pub const SECOND_CENTS: usize = 3;
pub const RING: usize = 4;
pub const PITCH_MOD: usize = 5;
pub const FIRST_SILENT: usize = 6;
pub const MOD_DEPTH: usize = 7;
pub const BRIGHT: usize = 8;
pub const TIME: usize = 9;
pub const VEL_LEVEL: usize = 10;
pub const VEL_WAVE: usize = 11;
pub const VIBRATO: usize = 12;
pub const WIDTH: usize = 16;
pub const TRANSPOSE: usize = 17;
pub const OCT: usize = 18;
pub const SEMI: usize = 19;
pub const CENTS: usize = 20;
pub const GAIN: usize = 21;
pub const GRAIN: usize = 22;
/// Line 1's first setting.
pub const FIRST_LINE: usize = 23;
pub const PER_LINE: usize = 5 + 3 * PER_ENVELOPE;
/// Eight rates, eight levels, the step that is held and the last.
pub const PER_ENVELOPE: usize = 18;

const PLAYED: &[&str] = &["1", "2", "1 and 1", "1 and 2"];
const PITCH_MODS: &[&str] = &["Off", "Noise", "Line 1"];

/// The settings of an envelope: how it is called in a key and in words, its rates and levels, the
/// held step and the last.
#[rustfmt::skip]
macro_rules! envelope {
    ($line:literal, $key:literal, $name:literal, $rates:expr, $levels:expr, $sustain:expr, $end:expr) => {
        envelope!(@ $line, $key, $name, $rates, $levels, $sustain, $end, 1, 2, 3, 4, 5, 6, 7, 8)
    };
    (@ $line:literal, $key:literal, $name:literal, $rates:expr, $levels:expr, $sustain:expr, $end:expr, $($n:literal),*) => {
        [
            $(ParamSpec::int(
                concat!("l", $line, "_", $key, "_r", $n),
                concat!("Line ", $line, " ", $name, " rate ", $n), 0.0, 99.0, $rates[$n - 1],
            ),)*
            $(ParamSpec::int(
                concat!("l", $line, "_", $key, "_l", $n),
                concat!("Line ", $line, " ", $name, " level ", $n), 0.0, 99.0, $levels[$n - 1],
            ),)*
            ParamSpec::int(
                concat!("l", $line, "_", $key, "_sustain"),
                concat!("Line ", $line, " ", $name, " held step"), 0.0, 8.0, $sustain,
            ),
            ParamSpec::int(
                concat!("l", $line, "_", $key, "_end"),
                concat!("Line ", $line, " ", $name, " last step"), 1.0, 8.0, $end,
            ),
        ]
    };
}

#[rustfmt::skip]
macro_rules! of_line {
    ($line:literal) => {
        (
            [
                ParamSpec::enumeration(
                    concat!("l", $line, "_first"), concat!("Line ", $line, " wave"), waves::WAVES, 0,
                ),
                ParamSpec::enumeration(
                    concat!("l", $line, "_second"), concat!("Line ", $line, " wave in turn"), SECOND_WAVES, 0,
                ),
                ParamSpec::enumeration(
                    concat!("l", $line, "_window"), concat!("Line ", $line, " window"), waves::WINDOWS, 0,
                ),
                ParamSpec::int(
                    concat!("l", $line, "_level_key"), concat!("Line ", $line, " key to level speed"), 0.0, 9.0, 0.0,
                ),
                ParamSpec::int(
                    concat!("l", $line, "_wave_key"), concat!("Line ", $line, " key to wave"), 0.0, 9.0, 2.0,
                ),
            ],
            envelope!($line, "level", "level", [92.0, 45.0, 60.0, 50.0, 50.0, 50.0, 50.0, 50.0],
                [99.0, 84.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0], 2.0, 3.0),
            envelope!($line, "wave", "wave", [95.0, 50.0, 55.0, 50.0, 50.0, 50.0, 50.0, 50.0],
                [90.0, 48.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0], 2.0, 3.0),
            envelope!($line, "pitch", "pitch", [50.0; 8], [0.0; 8], 0.0, 1.0),
        )
    };
}

/// The wave that takes turns with the first, or none.
const SECOND_WAVES: &[&str] = &[
    "Off",
    "Saw",
    "Square",
    "Pulse",
    "Double sine",
    "Saw pulse",
    "Resonance",
    "Double pulse",
    "Silent",
];

const OWN: [ParamSpec; FIRST_LINE] = [
    ParamSpec::boolean("active", "Active", true),
    ParamSpec::enumeration("lines", "Lines", PLAYED, 2),
    ParamSpec::int("l2_semi", "Second line semitones", -48.0, 48.0, 0.0).unit("st"),
    ParamSpec::float("l2_cents", "Second line cents", -100.0, 100.0, 7.0)
        .unit("cents")
        .modulated_by(PortId::ParamMod2),
    ParamSpec::boolean("ring", "Ring modulation", false),
    ParamSpec::enumeration("pitch_mod", "Second line's pitch moved by", PITCH_MODS, 0),
    ParamSpec::boolean("l1_silent", "First line only modulates", false),
    ParamSpec::float("mod_depth", "Modulation depth", 0.0, 2.0, 1.0)
        .modulated_by(PortId::ParamMod4),
    ParamSpec::float("bright", "Brightness", -8.0, 8.0, 0.0)
        .unit("oct")
        .modulated_by(PortId::ParamMod1),
    ParamSpec::float("env_time", "Envelope time", 0.25, 4.0, 1.0)
        .log()
        .modulated_by(PortId::ParamMod3),
    ParamSpec::float("vel_level", "Velocity to level", 0.0, 1.0, 0.5),
    ParamSpec::float("vel_wave", "Velocity to wave", 0.0, 1.0, 0.3),
    ParamSpec::enumeration("vibrato_wave", "Vibrato wave", steps::VIBRATOS, 0),
    ParamSpec::int("vibrato_delay", "Vibrato delay", 0.0, 99.0, 0.0),
    ParamSpec::int("vibrato_rate", "Vibrato rate", 0.0, 99.0, 50.0),
    ParamSpec::int("vibrato_depth", "Vibrato depth", 0.0, 99.0, 0.0),
    ParamSpec::float("width", "Width", 0.0, 1.0, 0.0),
    ParamSpec::int("transpose", "Transpose", -24.0, 24.0, 0.0).unit("st"),
    ParamSpec::int("detune_oct", "Octave", -5.0, 5.0, 0.0),
    ParamSpec::int("detune_semi", "Semitones", -12.0, 12.0, 0.0).unit("st"),
    ParamSpec::float("detune_cents", "Cents", -100.0, 100.0, 0.0)
        .unit("cents")
        .step(1.0),
    ParamSpec::float("gain", "Gain", 0.0, 1.0, 0.5).modulated_by(PortId::GainMod),
    ParamSpec::boolean("grain", "The chip's grain", false),
];

/// The node's own settings and those of each line, in one list.
pub static PARAMS: [ParamSpec; FIRST_LINE + 2 * PER_LINE] = {
    let mut all = [OWN[0]; FIRST_LINE + 2 * PER_LINE];
    let mut at = 0;
    while at < FIRST_LINE {
        all[at] = OWN[at];
        at += 1;
    }
    let lines = [of_line!(1), of_line!(2)];
    let mut line = 0;
    while line < 2 {
        let mut i = 0;
        while i < 5 {
            all[at + i] = lines[line].0[i];
            i += 1;
        }
        i = 0;
        while i < PER_ENVELOPE {
            all[at + 5 + i] = lines[line].1[i];
            all[at + 5 + PER_ENVELOPE + i] = lines[line].2[i];
            all[at + 5 + 2 * PER_ENVELOPE + i] = lines[line].3[i];
            i += 1;
        }
        at += PER_LINE;
        line += 1;
    }
    all
};

/// The settings of a line.
#[derive(Clone, Copy)]
pub struct Panel {
    pub first: usize,
    /// 0 for none, else the wave and one more.
    pub second: usize,
    pub window: usize,
    pub level_key: u8,
    pub wave_key: u8,
    /// Level, wave, pitch.
    pub steps: [Steps; 3],
}

impl Panel {
    pub const EMPTY: Panel = Panel {
        first: 0,
        second: 0,
        window: 0,
        level_key: 0,
        wave_key: 0,
        steps: [Steps {
            rates: [0; 8],
            levels: [0; 8],
            sustain: 0,
            end: 1,
        }; 3],
    };

    pub fn set(&mut self, field: usize, value: f32) {
        let number = value as u8;
        match field {
            0 => self.first = value as usize,
            1 => self.second = value as usize,
            2 => self.window = value as usize,
            3 => self.level_key = number,
            4 => self.wave_key = number,
            _ => {
                let (envelope, field) = ((field - 5) / PER_ENVELOPE, (field - 5) % PER_ENVELOPE);
                let steps = &mut self.steps[envelope.min(2)];
                match field {
                    0..=7 => steps.rates[field] = number,
                    8..=15 => steps.levels[field - 8] = number,
                    16 => steps.sustain = number,
                    _ => steps.end = number,
                }
            }
        }
    }

    pub fn tone(&self) -> Tone {
        Tone {
            first: self.first,
            second: self.second.checked_sub(1).unwrap_or(self.first),
            window: self.window,
        }
    }
}
