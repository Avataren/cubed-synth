//! From the numbers of the panel to the chip's instrument.

use cubed_sid::instrument::{Line, Meant, Oscillator, Program, Role, Table, Vibrato};
use cubed_sid::player::{frame_cycles, PAL_FRAME_CYCLES};
use cubed_sid::revision::{RevisionProfile, GT_REF, R2, R3, R4, R4AR};
use cubed_sid::{SidModel, PAL_CLOCK_HZ};

use super::panel::*;

/// The choices of `chip`.
pub fn chip(choice: f32) -> (SidModel, &'static RevisionProfile) {
    let profile = match choice as usize {
        1 => return (SidModel::Sid8580, &R3),
        2 => &R2,
        3 => &R4,
        4 => &R4AR,
        5 => &GT_REF,
        _ => &R3,
    };
    (SidModel::Sid6581, profile)
}

/// Seconds between two frames, for the choices of `frames`: the video frame of a European C64 (312
/// lines of 63 cycles), of an American one (263 of 65, at 1022727 Hz), and what a player that is
/// called more often has of the first.
pub fn frame_seconds(choice: f32) -> f64 {
    let times = match choice as usize {
        1 => return 263.0 * 65.0 / 1_022_727.0,
        2 => 2,
        3 => 3,
        4 => 4,
        5 => 6,
        6 => 8,
        _ => return f64::from(PAL_FRAME_CYCLES) / PAL_CLOCK_HZ,
    };
    f64::from(frame_cycles(times)) / PAL_CLOCK_HZ
}

/// Takes over what has changed: the setting `index` of all of `set`.
pub fn apply(program: &mut Program, index: usize, set: &[f32; PARAMS_LEN]) {
    let int = |index: usize| set[index] as i32;
    let on = |index: usize| set[index] != 0.0;
    let nibbles = |high: usize, low: usize| (int(high) as u8) << 4 | int(low) as u8 & 15;
    match index {
        ATTACK | DECAY => program.ad = nibbles(ATTACK, DECAY),
        SUSTAIN | RELEASE => program.sr = nibbles(SUSTAIN, RELEASE),
        FIRST => program.first = int(FIRST) as u8,
        VOLUME => program.volume = int(VOLUME) as u8,
        FILTER => program.filter = int(FILTER) as u8,
        FILTERED => {
            program.filtered = match int(FILTERED) {
                1 => 0b001,
                2 => 0b110,
                _ => 0b111,
            }
        }
        VIBRATO_BY | VIBRATO_FRAMES | VIBRATO_DELAY => {
            program.vibrato = Vibrato {
                in_steps: on(VIBRATO_BY),
                frames: int(VIBRATO_FRAMES) as u8,
                delay: int(VIBRATO_DELAY) as u8,
            }
        }
        FIRST_ON => program.first_is_heard = on(FIRST_ON),
        OSC2..PITCH_STEPS => {
            let which = (index - OSC2) / PER_OSC;
            let at = |i: usize| int(OSC2 + which * PER_OSC + i);
            program.others[which] = Oscillator {
                role: match at(0) {
                    1 => Role::Follows,
                    2 => Role::Own,
                    3 => Role::Modulates,
                    _ => Role::Off,
                },
                semitones: at(1),
                steps: at(2),
                wave: at(3) as u8,
                pulse: at(4),
            };
        }
        PITCH_STEPS => program.smooth = !on(PITCH_STEPS),
        WAVE_ROWS | WAVE_LOOP => {
            (program.wave.count, program.wave.back) =
                (int(WAVE_ROWS) as usize, int(WAVE_LOOP) as usize);
        }
        PULSE_ROWS | PULSE_LOOP => {
            (program.pulse.count, program.pulse.back) =
                (int(PULSE_ROWS) as usize, int(PULSE_LOOP) as usize);
        }
        FILTER_ROWS | FILTER_LOOP => {
            (program.cutoff.count, program.cutoff.back) =
                (int(FILTER_ROWS) as usize, int(FILTER_LOOP) as usize);
        }
        WAVE_TABLE..PULSE_TABLE => {
            let row = (index - WAVE_TABLE) / PER_WAVE_ROW;
            let at = |i: usize| int(WAVE_TABLE + row * PER_WAVE_ROW + i);
            let row = &mut program.wave.rows[row];
            row.wave = at(0) as u8;
            row.note = at(1) as i16;
            row.meant = match at(2) {
                1 => Meant::Fixed,
                2 => Meant::Before,
                _ => Meant::Key,
            };
            row.frames = at(3) as u8;
            row.slide = at(4);
        }
        PULSE_TABLE..FILTER_TABLE => line(&mut program.pulse, index - PULSE_TABLE, set[index]),
        FILTER_TABLE.. => line(&mut program.cutoff, index - FILTER_TABLE, set[index]),
        _ => {}
    }
}

fn line<const N: usize>(table: &mut Table<Line, N>, at: usize, value: f32) {
    let row = &mut table.rows[at / PER_SWEEP_ROW];
    match at % PER_SWEEP_ROW {
        0 => row.to = value as i16,
        _ => row.frames = value as u8,
    }
}
