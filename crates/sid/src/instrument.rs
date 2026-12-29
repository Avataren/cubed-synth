//! An instrument for one note on a chip of its own.
//!
//! A sound on a C64 is a small program: the player that is called once a frame, 50 times a second
//! mostly, writes other registers each time. An instrument is what it goes by. The **wave table**
//! says row by row which waveform sounds at which note and for how many frames, two tables of
//! **lines** move the pulse width and the cutoff, and there is a vibrato. The envelope is the chip's.
//!
//! [`Program`] holds the instrument, [`Player`] plays a note of it: [`Player::start`], then
//! [`Player::frame`] once a frame, [`Player::release`] when the key comes up. Nothing in here
//! allocates, whatever the numbers are.
//!
//! The order of things in a frame, and the registers with their spacing of nine cycles, are those of
//! [`SidSongPlayer`](super::SidSongPlayer), which has them from GoatTracker: a song's instrument with
//! the same numbers here writes the same registers at the same cycles (`instrument/tests.rs`). What
//! is not the player's: a note's own first frame has its pitch, pulse width and filter already; the
//! pitch comes in hertz, so that glides and bends are nothing special; and there are three
//! oscillators to a note if it wants them.

use super::chip::{Chip, FILTER_OUTSIDE, REG_FC_HI, REG_FC_LO, REG_MODE_VOL, REG_RES_FILT};
use super::waveform::GATE;
use super::PAL_CLOCK_HZ;

mod lines;
#[cfg(test)]
mod tests;
mod vibrato;

use lines::Sweep;
pub use lines::{Line, Table};
use vibrato::Swing;
pub use vibrato::Vibrato;

pub const WAVE_ROWS: usize = 24;
pub const LINES: usize = 8;

/// The highest value of the frequency register.
const TOP: f64 = 65_535.0;

/// How the note of a row is meant.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Meant {
    /// Semitones from the key.
    #[default]
    Key,
    /// A note whatever key is played: 0 is C-0, 57 the A of 440 Hz.
    Fixed,
    /// It stays what it is.
    Before,
}

/// A row of the wave table.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WaveRow {
    /// The control register: 16 triangle, 32 saw, 64 pulse, 128 noise, with 1 gate, 2 sync, 4 ring,
    /// 8 test. 0 leaves it as it is; 0xE0 to 0xEF are the lower four bits alone, no waveform.
    pub wave: u8,
    pub note: i16,
    pub meant: Meant,
    /// Frames it stands, 1 at least.
    pub frames: u8,
    /// Added to the frequency register every frame, but not in one in which the row sets the note:
    /// it begins on it. Past the end of the register it goes on at the other one, as on the chip.
    pub slide: i32,
}

/// What the second or the third oscillator does.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Role {
    #[default]
    Off,
    /// What the first does.
    Follows,
    /// It keeps its wave, at the key.
    Own,
    /// It runs for the one it modulates and is not heard.
    Modulates,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Oscillator {
    pub role: Role,
    /// How far from the first, or from the key: semitones, and steps of the frequency register.
    pub semitones: i32,
    pub steps: i32,
    /// The control register, where the wave table is not followed.
    pub wave: u8,
    /// How much wider its pulse is than the first one's.
    pub pulse: i32,
}

/// An instrument.
#[derive(Clone, Debug)]
pub struct Program {
    /// The envelope's registers: attack and decay, sustain and release.
    pub ad: u8,
    pub sr: u8,
    /// The control register in the note's first frame; the tables begin with the second then. 0: no
    /// such frame.
    pub first: u8,
    /// The master volume, 0 to 15.
    pub volume: u8,
    /// Low 1, band 2, high 4; 0: nothing goes through the filter.
    pub filter: u8,
    /// The oscillators that go through it, a bit each.
    pub filtered: u8,
    pub wave: Table<WaveRow, WAVE_ROWS>,
    /// Both from where the hand has them: see [`Hands`].
    pub pulse: Table<Line, LINES>,
    pub cutoff: Table<Line, LINES>,
    pub vibrato: Vibrato,
    /// Whether the first oscillator is heard.
    pub first_is_heard: bool,
    /// The second and the third.
    pub others: [Oscillator; 2],
    /// The clock the pitch is reckoned with: the chip's, unless somebody wants the numbers of
    /// GoatTracker's note table (`GT_TABLE_CLOCK_HZ`).
    pub clock_hz: f64,
    /// The pitch goes on between the frames: [`Player::bend`] is called.
    pub smooth: bool,
}

impl Default for Program {
    /// A pulse wave that stands.
    fn default() -> Program {
        let mut wave: Table<WaveRow, WAVE_ROWS> = Table {
            count: 1,
            ..Table::default()
        };
        wave.rows[0].wave = 0x41;
        Program {
            ad: 0x09,
            sr: 0xA5,
            first: 0,
            volume: 15,
            filter: 0,
            filtered: 7,
            wave,
            pulse: Table::default(),
            cutoff: Table::default(),
            vibrato: Vibrato::default(),
            first_is_heard: true,
            others: [Oscillator::default(); 2],
            clock_hz: PAL_CLOCK_HZ,
            smooth: false,
        }
    }
}

/// What is moved from outside while the note sounds, as it is in this frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hands {
    /// The key's pitch.
    pub hz: f64,
    /// The pulse width's register, 0 to 4095, to which the table adds.
    pub pulse: f64,
    /// The cutoff's, 0 to 2047, and how many octaves above that it is meant.
    pub cutoff: f64,
    pub octaves: f64,
    /// 0 to 15.
    pub resonance: f64,
    /// The vibrato's depth: cents to either side, or steps of the register a frame.
    pub vibrato: f64,
    /// Octaves by which the third oscillator is moved.
    pub third: f64,
    /// Whether there is a sound from outside.
    pub outside: bool,
}

impl Default for Hands {
    fn default() -> Hands {
        Hands {
            hz: 440.0,
            pulse: 2048.0,
            cutoff: 1024.0,
            octaves: 0.0,
            resonance: 8.0,
            vibrato: 0.0,
            third: 0.0,
            outside: false,
        }
    }
}

/// How a note begins.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Start {
    /// The envelope at 0 and its counters too, whatever sounded: every note begins alike.
    Clean,
    /// The gate goes up and nothing else, as on the chip: the envelope goes on from where it is, and
    /// its counter may have to go round first (up to 33 ms).
    Gate,
    /// As GoatTracker's players do it against that: two frames with the gate down and the envelope
    /// at its fastest release, then the note.
    Hard,
}

/// Frames of silence before a note that begins with [`Start::Hard`], and the envelope's registers in
/// them.
pub const QUIET_FRAMES: u8 = 2;
const QUIET_AD: u8 = 0x0F;

/// Registers of a chip that are written.
pub const REGISTERS: usize = 25;
/// Cycles between two register writes of a frame, and more before a control register: what the
/// instructions of a player take (`player.rs`).
const WRITE_SPACING: u64 = 9;
const CONTROL_EXTRA: u64 = 4;
/// The order in which they are written, the second and third oscillator as the first.
const FILTER_ORDER: [u8; 4] = [REG_FC_LO, REG_FC_HI, REG_MODE_VOL, REG_RES_FILT];
const VOICE_ORDER: [u8; 7] = [2, 3, 6, 5, 0, 1, CONTROL];
const CONTROL: u8 = 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Note {
    Key(i16),
    Fixed(i16),
}

/// Plays one note after the other of an instrument.
#[derive(Clone, Debug)]
pub struct Player {
    /// The registers as they were last written; none before the first time.
    written: Option<[u8; REGISTERS]>,
    /// The next frame is a note's first, and all of it is written at one time.
    fresh: bool,
    at_once: bool,
    /// Frames of silence that are still to come.
    quiet: u8,
    /// The key is down.
    held: bool,
    /// The first oscillator's control register, as the table has it.
    control: u8,
    /// The row that stands, and for how many more frames. None before the first and after the last.
    row: Option<usize>,
    left: u8,
    /// The table is through.
    ended: bool,
    note: Note,
    /// The key's pitch in the last frame: that of the note which ends in the silence before a new one.
    hz: f64,
    /// How far the pitch has slid, in steps of the register: once around is where it was.
    slide: u16,
    /// Octaves by which each oscillator is lower than it should be, for a note the chip cannot
    /// reach.
    folded: [f64; 3],
    swing: Swing,
    pulse: Sweep,
    cutoff: Sweep,
}

impl Default for Player {
    fn default() -> Player {
        Player::new()
    }
}

impl Player {
    pub fn new() -> Player {
        Player {
            written: None,
            fresh: false,
            at_once: false,
            quiet: 0,
            held: false,
            control: 0,
            row: None,
            left: 0,
            ended: true,
            note: Note::Key(0),
            hz: 0.0,
            slide: 0,
            folded: [0.0; 3],
            swing: Swing::default(),
            pulse: Sweep::default(),
            cutoff: Sweep::default(),
        }
    }

    /// The next [`frame`](Self::frame) is the first of a note, or, with [`Start::Hard`], the first
    /// of the silence before it.
    pub fn start(&mut self, how: Start, chip: &mut Chip) {
        self.quiet = 0;
        match how {
            Start::Clean => {
                chip.close();
                self.at_once = true;
                self.fresh = true;
                self.gate_down();
            }
            Start::Gate => {
                self.write_gate_down(chip);
                self.fresh = true;
            }
            Start::Hard => {
                self.quiet = QUIET_FRAMES;
                self.fresh = false;
            }
        }
        self.held = how != Start::Hard;
    }

    /// The key comes up: every gate goes down, at once.
    pub fn release(&mut self, chip: &mut Chip) {
        self.held = false;
        self.write_gate_down(chip);
    }

    /// Whether the note that was started waits for the end of the silence before it.
    pub fn waits(&self) -> bool {
        self.quiet > 0
    }

    /// Whether nothing more is heard of the note unless a key is struck: the envelopes are closed,
    /// and no row to come opens a gate.
    pub fn is_over(&self, program: &Program, chip: &Chip) -> bool {
        !self.fresh
            && self.quiet == 0
            && chip.is_closed()
            && !(self.held && self.may_strike(program))
    }

    /// Whether the wave table may still open the gate: it goes on, and there is a row that has it
    /// open after one that has it closed.
    fn may_strike(&self, program: &Program) -> bool {
        if self.ended {
            return false;
        }
        let table = &program.wave;
        let from = match table.back() {
            Some(back) => back.min(self.row.unwrap_or(0)),
            None => self.row.unwrap_or(0),
        };
        let rows = table.rows[..table.count()].iter().skip(from);
        let (mut opens, mut closes) = (false, self.control & GATE == 0);
        for row in rows.filter(|row| row.wave != 0) {
            opens |= row.wave & GATE != 0;
            closes |= row.wave & GATE == 0;
        }
        opens && closes
    }

    fn gate_down(&mut self) {
        if let Some(written) = &mut self.written {
            for voice in written.chunks_mut(7).take(3) {
                voice[CONTROL as usize] &= !GATE;
            }
        }
    }

    fn write_gate_down(&mut self, chip: &mut Chip) {
        // (A frame may have writes on their way: they come first.)
        chip.flush_writes();
        self.gate_down();
        if let Some(written) = &self.written {
            for i in 0..3 {
                let reg = 7 * i + CONTROL;
                chip.write(reg, written[reg as usize]);
            }
        }
    }

    /// One frame: the tables go on, and the registers that change are written, spaced as a player's
    /// (they are waiting in the chip on return: [`Chip::write_after`]).
    pub fn frame(&mut self, program: &Program, hands: &Hands, chip: &mut Chip) {
        if self.quiet > 0 {
            self.tables(program);
            let before = Hands {
                hz: self.hz,
                ..*hands
            };
            let mut registers = self.registers(program, &before, chip);
            for voice in registers.chunks_mut(7).take(3) {
                voice[5] = QUIET_AD;
                voice[6] = 0;
            }
            self.write(&registers, chip);
            self.quiet -= 1;
            if self.quiet == 0 {
                self.fresh = true;
                self.held = true;
            }
            return;
        }
        if std::mem::take(&mut self.fresh) {
            self.begin(program);
            if program.first != 0 {
                self.control = program.first;
            } else {
                self.tables(program);
            }
        } else {
            self.tables(program);
        }
        self.hz = hands.hz;
        let registers = self.registers(program, hands, chip);
        let clean = self.at_once;
        self.write(&registers, chip);
        self.hear(program, chip);
        if clean && !hands.outside {
            // The volume and the filter's modes have been set for long.
            chip.settle();
        }
    }

    /// The pitch between two frames, `part` of the way to the next: the key where the hand has it by
    /// now, and the vibrato on its way.
    pub fn bend(&mut self, program: &Program, hands: &Hands, part: f64, chip: &mut Chip) {
        let Some(mut written) = self.written.filter(|_| self.quiet == 0) else {
            return;
        };
        for i in 0..3 {
            let register = self.frequency(i, program, hands, Some(part));
            let [low, high] = register.to_le_bytes();
            for (reg, val) in [(7 * i, low), (7 * i + 1, high)] {
                if written[reg] != val {
                    chip.write(reg as u8, val);
                    written[reg] = val;
                }
            }
        }
        self.written = Some(written);
    }

    /// From the first row, at the note it begins with.
    fn begin(&mut self, program: &Program) {
        let first = program.wave.rows[0];
        self.note = match first.meant {
            Meant::Key => Note::Key(first.note),
            Meant::Fixed => Note::Fixed(first.note),
            Meant::Before => Note::Key(0),
        };
        self.folded = [NOT_YET; 3];
        self.slide = 0;
        self.row = None;
        self.left = 0;
        self.ended = false;
        self.control = 0;
        self.swing.begin(&program.vibrato, program.first == 0);
        self.pulse.begin();
        self.cutoff.begin();
    }

    /// The tables' part of a frame.
    fn tables(&mut self, program: &Program) {
        let noted = self.wave_step(&program.wave);
        self.swing.step(&program.vibrato, noted);
        self.pulse.step(&program.pulse);
        self.cutoff.step(&program.cutoff);
    }

    /// The wave table's; whether a row set a note.
    fn wave_step(&mut self, table: &Table<WaveRow, WAVE_ROWS>) -> bool {
        if self.ended {
            return false;
        }
        let mut noted = false;
        if self.left == 0 {
            let next = match self.row {
                None => (table.count() > 0).then_some(0),
                Some(row) => table.after(row),
            };
            let Some(next) = next else {
                self.ended = true;
                return false;
            };
            self.row = Some(next);
            let row = table.rows[next];
            self.left = row.frames.max(1);
            match row.wave {
                0 => {}
                low @ 0xE0..=0xEF => self.control = low & 0x0F,
                wave => self.control = wave,
            }
            noted = row.meant != Meant::Before;
            match row.meant {
                Meant::Key => self.note = Note::Key(row.note),
                Meant::Fixed => self.note = Note::Fixed(row.note),
                Meant::Before => {}
            }
            if noted {
                self.slide = 0;
                self.folded = [NOT_YET; 3];
            }
        }
        self.left -= 1;
        if let Some(row) = self.row.filter(|_| !noted) {
            self.slide = self.slide.wrapping_add(table.rows[row].slide as u16);
        }
        noted
    }

    /// An oscillator's frequency register, `part` of the way to the next frame.
    fn frequency(&mut self, i: usize, program: &Program, hands: &Hands, part: Option<f64>) -> u16 {
        let other = i.checked_sub(1).map(|i| program.others[i]);
        let other = match other {
            Some(other) if other.role == Role::Off => return 0,
            Some(other) => other,
            None => Oscillator {
                role: Role::Follows,
                ..Oscillator::default()
            },
        };
        let follows = other.role == Role::Follows;
        let note = if follows { self.note } else { Note::Key(0) };
        let mut semitones = f64::from(other.semitones);
        let hz = match note {
            Note::Key(from) => {
                semitones += f64::from(from);
                hands.hz
            }
            Note::Fixed(note) => {
                semitones += f64::from(note) - 57.0;
                440.0
            }
        };
        let per_hz = 16_777_216.0 / program.clock_hz;
        let meant = hz * (semitones / 12.0).exp2() * per_hz;
        if let Note::Key(_) = note {
            // (A bend across the chip's highest note does not leap; a key that is far from the last
            // one does.)
            let over = (meant / TOP).log2().clamp(-1.0, 20.0);
            let folded = self.folded[i];
            if folded == NOT_YET || !(folded - 1.25..=folded + 0.25).contains(&over) {
                self.folded[i] = over.ceil().max(0.0);
            }
        } else {
            self.folded[i] = 0.0;
        }
        let (cents, steps) = self.swing.at(&program.vibrato, hands.vibrato, part);
        let mut octaves = cents / 1200.0 - self.folded[i];
        if i == 2 {
            octaves += hands.third;
        }
        let register = (meant * octaves.exp2()).round() + f64::from(other.steps) + steps;
        // (What is no number is 0.) A note stops at the end of the register, a slide goes round it.
        let register = register.round().clamp(0.0, TOP) as u16;
        register.wrapping_add(if follows { self.slide } else { 0 })
    }

    /// All registers as this frame has them.
    fn registers(&mut self, program: &Program, hands: &Hands, chip: &Chip) -> [u8; REGISTERS] {
        let mut out = [0u8; REGISTERS];
        let gate = if self.held { 0xFF } else { !GATE };
        for (i, voice) in out.chunks_mut(7).take(3).enumerate() {
            let other = i.checked_sub(1).map(|i| program.others[i]);
            if other.is_some_and(|other| other.role == Role::Off) {
                continue;
            }
            let part = program.smooth.then_some(0.0);
            let [low, high] = self.frequency(i, program, hands, part).to_le_bytes();
            let wider = other.map_or(0, |other| other.pulse);
            let width = hands.pulse + self.pulse.value() + f64::from(wider);
            // (It goes round in the register's twelve bits.)
            let width = (width.round() as i32 & 0xFFF) as u16;
            // What the first frame has for one of them it has for all.
            let first = program.first != 0 && self.row.is_none() && !self.ended;
            let control = match other {
                Some(other) if other.role != Role::Follows && !first => other.wave,
                _ => self.control,
            };
            let gate = match other {
                Some(other) if other.role == Role::Modulates => gate & !GATE,
                _ => gate,
            };
            let [width_low, width_high] = width.to_le_bytes();
            voice.copy_from_slice(&[
                low,
                high,
                width_low,
                width_high,
                control & gate,
                program.ad,
                program.sr,
            ]);
        }
        let cutoff = (hands.cutoff + self.cutoff.value()).round();
        let mut cutoff = cutoff.clamp(0.0, 2047.0) as u16;
        if hands.octaves != 0.0 && program.filter != 0 {
            cutoff = chip.cutoff_moved(cutoff, hands.octaves);
        }
        out[REG_FC_LO as usize] = (cutoff & 7) as u8;
        out[REG_FC_HI as usize] = (cutoff >> 3) as u8;
        let resonance = hands.resonance.round().clamp(0.0, 15.0) as u8;
        let mut through = 0;
        if program.filter != 0 {
            through = program.filtered & 7;
            if hands.outside {
                through |= FILTER_OUTSIDE;
            }
        }
        out[REG_RES_FILT as usize] = resonance << 4 | through;
        out[REG_MODE_VOL as usize] = (program.filter & 7) << 4 | (program.volume & 15);
        out
    }

    /// Writes what has changed, each register at its own time in the frame.
    fn write(&mut self, registers: &[u8; REGISTERS], chip: &mut Chip) {
        let at_once = std::mem::take(&mut self.at_once);
        if self.written.is_none() || at_once {
            chip.flush_writes();
        }
        let mut at = 0;
        let mut put = |reg: u8| {
            if reg % 7 == CONTROL && reg < REG_FC_LO {
                at += CONTROL_EXTRA;
            }
            let val = registers[reg as usize];
            if self.written.is_none_or(|w| w[reg as usize] != val) {
                if at_once {
                    chip.write(reg, val);
                } else {
                    chip.write_after(at, reg, val);
                }
            }
            at += WRITE_SPACING;
        };
        FILTER_ORDER.into_iter().for_each(&mut put);
        for voice in 0..3 {
            VOICE_ORDER.iter().for_each(|reg| put(7 * voice + reg));
        }
        self.written = Some(*registers);
    }

    /// Says to the chip which of its oscillators are heard.
    fn hear(&self, program: &Program, chip: &mut Chip) {
        let mut heard = u8::from(program.first_is_heard);
        for (i, other) in program.others.iter().enumerate() {
            if matches!(other.role, Role::Follows | Role::Own) {
                heard |= 2 << i;
            }
        }
        if heard != chip.voice_mask() {
            chip.set_voice_mask(heard);
        }
    }
}

/// Of `folded`: to be worked out with the note's pitch.
const NOT_YET: f64 = f64::INFINITY;
