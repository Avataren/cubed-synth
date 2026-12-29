//! What an instrument of Adlib Tracker II does while it sounds, in the table of the node.
//!
//! There a table of registers goes on row by row, one of notes and one of the pitch beside it,
//! each at its own pace. Here all is one table of sixteen rows of a note and a modulation. So the
//! first two are played as the tracker does it, tick by tick, and what came of that is written
//! down, with the way back where they go round. Taken over are
//!
//! * the notes, from the key or fixed,
//! * the level of a modulator, the pitch slides of the registers' table in whole semitones, and
//!   as the voice's own registers those of the first row,
//! * the table of the pitch as a vibrato as wide, as fast and as late.
//!
//! What is lost: levels of what is heard, waves, envelopes, feedback and sides that change after
//! the first row, struck again notes, rows beyond the sixteenth, and what follows a key-off.

use std::collections::HashMap;

use cubed_opl::a2::model::{ArpeggioMacro, FmMacro, FmMacroStep, VibratoMacro};
use serde_json::{json, Value};

use super::super::voice::{Registers, Settings, LONGEST, ROWS};
use super::a2::cents;

/// The tables of an instrument, and how often a second they go on.
pub(super) struct Tables<'a> {
    pub registers: Option<&'a FmMacro>,
    /// The columns of the registers' table that do nothing are not 0.
    pub off: [u8; 28],
    pub notes: Option<&'a ArpeggioMacro>,
    pub pitch: Option<&'a VibratoMacro>,
    pub rate: f64,
}

impl Default for Tables<'_> {
    fn default() -> Self {
        Tables {
            registers: None,
            off: [0; 28],
            notes: None,
            pitch: None,
            // The pace of a new song.
            rate: 50.0,
        }
    }
}

/// Which bits of which register a column of the table has: of the modulator, and twelve columns on
/// the same of the carrier.
const COLUMNS: [(usize, usize, u8); 11] = [
    (0, 4, 0xf0),
    (1, 4, 0x0f),
    (2, 6, 0xf0),
    (3, 6, 0x0f),
    (4, 8, 0x07),
    (6, 2, 0xc0),
    (7, 0, 0x0f),
    (8, 0, 0x80),
    (9, 0, 0x40),
    (10, 0, 0x10),
    (11, 0, 0x20),
];
const LEVEL: usize = 5;
const CONNECTION: usize = 24;
const FEEDBACK: usize = 25;
const SLIDE: usize = 26;

/// A table that is being played.
#[derive(Clone, Copy, Default, PartialEq, Eq, Hash)]
struct Playing {
    over: bool,
    /// The row, from 1; 0 before the first.
    at: u8,
    waited: u16,
}

impl Playing {
    /// The row after this one while the key is down, if there is one.
    fn next(&self, length: u8, begin: u8, rows: u8, key_off: u8) -> Option<u8> {
        let end = (begin as u16 + rows as u16).saturating_sub(1);
        let back = begin > 0 && rows > 0 && self.at as u16 == end;
        let next = if back { begin } else { self.at.checked_add(1)? };
        let held = key_off == 0 || next < key_off;
        (held && next <= length).then_some(next)
    }
}

/// What both tables have come to.
#[derive(Clone, Copy, Default, PartialEq, Eq, Hash)]
struct State {
    registers: Playing,
    notes: Playing,
    /// Of the last row of notes.
    note: u8,
    /// Steps of the F-number.
    slid: i32,
    modulation: i32,
}

impl<'a> Tables<'a> {
    pub fn of(
        registers: &'a FmMacro,
        off: [u8; 28],
        notes: &'a [ArpeggioMacro],
        pitch: &'a [VibratoMacro],
    ) -> Tables<'a> {
        let nth = |n: u8| (n as usize).checked_sub(1);
        Tables {
            registers: Some(registers),
            off,
            notes: nth(registers.arpeggio_table).and_then(|n| notes.get(n)),
            pitch: nth(registers.vibrato_table).and_then(|n| pitch.get(n)),
            ..Tables::default()
        }
    }

    /// The registers a note begins with, and the settings that move it.
    pub fn applied(&self, own: &Registers) -> (Registers, Settings) {
        let first = self.registers.and_then(|t| self.row(t, 1));
        let registers = first.map_or(*own, |row| self.merged(own, row));
        let mut set = Settings::new();
        self.rows(&registers, &mut set);
        self.vibrato(&mut set);
        (registers, set)
    }

    fn on(&self, column: usize) -> bool {
        self.off[column] == 0
    }

    /// A row that does something, by its number. One that stands no time is passed over.
    fn row(&self, table: &'a FmMacro, n: u8) -> Option<&'a FmMacroStep> {
        let here = n > 0 && n <= table.length;
        let row = here.then(|| table.steps.get(n as usize - 1)).flatten()?;
        (row.duration > 0).then_some(row)
    }

    /// The registers with a row over them.
    fn merged(&self, own: &Registers, row: &FmMacroStep) -> Registers {
        let mut r = *own;
        let mut put = |register: usize, bits: u8, from: u8| {
            r[register] = r[register] & !bits | from & bits;
        };
        for op in 0..2 {
            for (column, register, bits) in COLUMNS {
                if self.on(12 * op + column) {
                    put(register + op, bits, row.fm[register + op]);
                }
            }
            // The levels of a table are levels, those of an instrument attenuations.
            if self.on(12 * op + LEVEL) {
                put(2 + op, 0x3f, 63 - (row.fm[2 + op] & 63));
            }
        }
        for (column, bits) in [(CONNECTION, 0x01), (FEEDBACK, 0x0e)] {
            if self.on(column) {
                put(10, bits, row.fm[10]);
            }
        }
        r
    }

    /// One tick of both tables, as the tracker does it while the key is down.
    fn tick(&self, s: &mut State, level: i32) {
        if let Some(t) = self.registers.filter(|_| !s.registers.over) {
            let p = &mut s.registers;
            let row = (p.at as usize).checked_sub(1).and_then(|n| t.steps.get(n));
            p.waited += 1;
            if p.waited >= row.map_or(0, |r| r.duration as u16) {
                match p.next(t.length, t.loop_begin, t.loop_length, t.keyoff_pos) {
                    Some(next) => {
                        (p.at, p.waited) = (next, 0);
                        if let Some(row) = self.row(t, next) {
                            if self.on(LEVEL) {
                                s.modulation = (row.fm[2] & 63) as i32 - level;
                            }
                            if self.on(SLIDE) {
                                s.slid += row.freq_slide as i32;
                            }
                        }
                    }
                    None => p.over = true,
                }
            }
        }
        if let Some(t) = self.notes.filter(|t| !s.notes.over && t.speed > 0) {
            let p = &mut s.notes;
            p.waited += 1;
            if p.waited >= t.speed as u16 {
                p.waited = 0;
                match p.next(t.length, t.loop_begin, t.loop_length, t.keyoff_pos) {
                    Some(next) => {
                        p.at = next;
                        s.note = t.data.get(next as usize - 1).copied().unwrap_or(0);
                    }
                    None => p.over = true,
                }
            }
        }
    }

    /// The table of the node: what is heard tick by tick, as far as it goes before it is over or
    /// comes round.
    fn rows(&self, registers: &Registers, set: &mut Settings) {
        // (Twenty seconds of a new song.)
        const FAR: usize = 1000;
        let level = 63 - (registers[2] & 63) as i32;
        let mut state = State::default();
        let mut seen: HashMap<State, usize> = HashMap::new();
        let mut heard: Vec<(Value, i32)> = Vec::new();
        let mut back = None;
        while heard.len() < FAR {
            self.tick(&mut state, level);
            if let Some(before) = seen.insert(state, heard.len()) {
                back = Some(before);
                break;
            }
            // Where both are heard, the first is no modulator.
            let modulation = if registers[10] & 1 == 0 {
                state.modulation
            } else {
                0
            };
            heard.push((note(state.note, state.slid), modulation));
        }
        // Rows of the same, one of which begins where the way back leads.
        let mut rows: Vec<(&Value, i32, u32)> = Vec::new();
        let mut round = 0;
        for (tick, (note, modulation)) in heard.iter().enumerate() {
            let starts = back == Some(tick);
            match rows.last_mut() {
                Some(row) if (row.0, row.1) == (note, *modulation) && !starts => row.2 += 1,
                _ => rows.push((note, *modulation, 1)),
            }
            if starts {
                round = rows.len();
            }
        }
        // A last row that goes back to itself just stays, as the one before it if it is the same.
        if round == rows.len() {
            round = 0;
            if let [.., a, b] = rows[..] {
                if (a.0, a.1) == (b.0, b.1) {
                    rows.pop();
                }
            }
        }
        let still = |r: &(&Value, i32, u32)| *r.0 == json!(0) && r.1 == 0;
        if rows.iter().all(still) {
            return;
        }
        let fits = rows.len() <= ROWS && rows.iter().all(|r| r.2 <= LONGEST);
        rows.truncate(ROWS);
        let list: Vec<Value> = (rows.iter())
            .map(|(note, modulation, steps)| match modulation {
                0 => json!([note, (*steps).min(LONGEST)]),
                _ => json!([note, (*steps).min(LONGEST), modulation]),
            })
            .collect();
        set.insert("table".into(), json!(list));
        if fits && round > 0 {
            set.insert("loop".into(), json!(round));
        }
        set.insert("step_rate".into(), json!(self.rate));
    }

    /// The table of the pitch: as far as it goes at most, once round for a swing.
    fn vibrato(&self, set: &mut Settings) {
        let Some(t) = self.pitch.filter(|t| t.length > 0 && t.speed > 0) else {
            return;
        };
        let (begin, rows) = match (t.loop_begin, t.loop_length) {
            (0, _) | (_, 0) => return,
            (begin, rows) => (begin as usize - 1, rows as usize),
        };
        let Some(swing) = t.data.get(begin..begin + rows) else {
            return;
        };
        let most = swing.iter().map(|x| x.unsigned_abs()).max().unwrap_or(0);
        if most == 0 {
            return;
        }
        let ticks = t.speed as f64;
        let rate = self.rate / (ticks * rows as f64);
        let delay = (t.delay as f64 + begin as f64 * ticks) / self.rate;
        for (key, value) in [
            ("vibrato", cents(most as f64).round().min(200.0)),
            (
                "vibrato_rate",
                (rate.clamp(0.1, 20.0) * 100.0).round() / 100.0,
            ),
            ("vibrato_delay", (delay.min(5.0) * 100.0).round() / 100.0),
        ] {
            set.insert(key.into(), json!(value));
        }
    }
}

/// A row of notes with what the pitch has slid since: semitones from the key, or a fixed note by
/// its name.
fn note(row: u8, slid: i32) -> Value {
    // An octave of the chip is 342 steps of the F-number, each twice as many hertz in the next.
    const OCTAVE: i32 = 342;
    let (octaves, rest) = (slid.div_euclid(OCTAVE), slid.rem_euclid(OCTAVE));
    let part = (1.0 + rest as f64 / OCTAVE as f64).log2();
    let moved = (12.0 * (octaves as f64 + part)).round() as i32;
    if row & 0x80 == 0 {
        return json!((row as i32 + moved).clamp(-48, 95));
    }
    const NAMES: [&str; 12] = [
        "C-", "C#", "D-", "D#", "E-", "F-", "F#", "G-", "G#", "A-", "A#", "B-",
    ];
    let note = ((row & 0x7f) as i32 - 1 + moved).clamp(0, 95) as usize;
    json!(format!("{}{}", NAMES[note % 12], note / 12))
}
