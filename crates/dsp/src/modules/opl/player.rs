//! What a player of the time did: it turns the settings, the key and what moves them into the
//! chip's registers, every so often while the note sounds.

use cubed_opl::voice::{Drum, Model, Registers, Shape};
use cubed_simd::fast;

use super::panel::*;
use super::table::Table;
use crate::modules::kit::{exp2, semitones, sin_cycle};

/// An operator's settings, in the panel's order.
const TREMOLO: usize = 0;
const VIBRATO: usize = 1;
const HOLD: usize = 2;
const KSR: usize = 3;
const MULT: usize = 4;
const KSL: usize = 5;
const LEVEL: usize = 6;
const ATTACK: usize = 7;
const DECAY: usize = 8;
const SUSTAIN: usize = 9;
const RELEASE: usize = 10;
const WAVE: usize = 11;

/// The loudest an operator can be set.
const LOUDEST: f32 = 63.0;
/// The release of a voice that has none (0: it would sound for ever) once its key is up: some
/// 0.3 s to nothing.
const LETS_GO: u8 = 8;

/// What the node hears at a frame.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Heard {
    /// The pitch with the node's tuning and whatever moves it, and as the key has it.
    pub hz: f32,
    pub key: f32,
    pub feedback: f32,
    pub modulation: f32,
    pub second_cents: f32,
    pub vibrato: f32,
}

pub struct Player {
    pub set: [f32; PARAMS_LEN],
    /// Something was set since the registers were worked out.
    pub changed: bool,
    pub table: Table,
    registers: Registers,
    /// What they were worked out from.
    last: Heard,
    /// The key is down.
    down: bool,
    /// What the velocity leaves of the levels: of the operators that are heard, and of the others.
    left: [f32; 2],
    /// The block that each channel's pitch was last in.
    blocks: [Option<u32>; 2],
    /// The player's vibrato: seconds until it sets in, and where it is in its round.
    waits: f32,
    swing: f32,
    /// F-numbers for a Hz, in block 0.
    per_hz: f32,
}

impl Player {
    /// For a chip that runs at `native` Hz.
    pub fn new(native: f64) -> Player {
        Player {
            set: PARAMS.each_ref().map(|p| p.default as f32),
            changed: true,
            table: Table::new(),
            registers: Registers::default(),
            last: Heard::default(),
            down: false,
            left: [1.0; 2],
            blocks: [None; 2],
            waits: 0.0,
            swing: 0.0,
            per_hz: ((1u32 << 20) as f64 / native) as f32,
        }
    }

    /// The key goes down, this hard.
    pub fn note_on(&mut self, velocity: f32) {
        self.down = true;
        self.left = [VEL_LEVEL, VEL_MOD].map(|k| 1.0 - self.set[k] * (1.0 - velocity));
        self.blocks = [None; 2];
        (self.waits, self.swing) = (self.set[VIBRATO_DELAY], 0.0);
        self.table.start(&self.set);
        self.changed = true;
    }

    pub fn note_off(&mut self) {
        self.down = false;
        self.changed = true;
    }

    /// Whether the two voices of two are to be told apart, because they go to other sides.
    pub fn is_wide(&self) -> bool {
        self.registers.plays() == Shape::Twice
            && self.registers.model == Model::Opl3
            && self.set[PAN] != self.set[PAN2]
    }

    /// Whether the first or the second voice goes to the left and to the right.
    pub fn sides(&self) -> [[bool; 2]; 2] {
        // (An OPL2 has one output.)
        let stereo = self.registers.model == Model::Opl3;
        [PAN, PAN2].map(|pan| {
            let pan = if stereo { self.set[pan] } else { 0.0 };
            [pan != 2.0, pan != 1.0]
        })
    }

    /// Time passes until the next look at the registers.
    pub fn pass(&mut self, seconds: f32) {
        let late = seconds - self.waits;
        self.waits = fast::max(-late, 0.0);
        if late > 0.0 {
            self.swing += late * self.set[VIBRATO_RATE];
            self.swing -= self.swing.floor();
        }
    }

    /// The registers as they are to be now, or `None` if they are as before.
    pub fn registers(&mut self, heard: &Heard) -> Option<&Registers> {
        let swings = heard.vibrato > 0.0 && self.waits <= 0.0;
        if !self.changed && !swings && *heard == self.last {
            return None;
        }
        if self.changed {
            self.read_panel();
        }
        (self.changed, self.last) = (false, *heard);
        self.set_levels(heard);
        self.set_pitch(heard, swings);
        Some(&self.registers)
    }

    /// Everything that is only set and does not move.
    fn read_panel(&mut self) {
        let set = &self.set;
        let is = |index: usize| set[index] != 0.0;
        let r = &mut self.registers;
        r.model = if is(CHIP) { Model::Opl2 } else { Model::Opl3 };
        r.shape = match (set[DRUM] as usize, set[MODE] as usize) {
            (0, 1) => Shape::Four,
            (0, 2) => Shape::Twice,
            (0, _) => Shape::Two,
            (1, _) => Shape::Drum(Drum::Bass),
            (2, _) => Shape::Drum(Drum::Snare),
            (3, _) => Shape::Drum(Drum::Tom),
            (4, _) => Shape::Drum(Drum::Cymbal),
            _ => Shape::Drum(Drum::HiHat),
        };
        r.note_select = is(NOTE_SELECT);
        r.depth = (is(DEEP_TREMOLO) as u8) << 7 | (is(DEEP_VIBRATO) as u8) << 6;
        r.channels = [is(CONNECTION) as u8, is(CONNECTION2) as u8];
        for op in 0..4 {
            let of = |field: usize| set[OPERATORS + op * PER_OPERATOR + field] as u8;
            let mut release = of(RELEASE);
            if release == 0 && !self.down && r.hears(op) {
                release = LETS_GO;
            }
            r.ops[op] = [
                of(TREMOLO) << 7 | of(VIBRATO) << 6 | of(HOLD) << 5 | of(KSR) << 4 | of(MULT),
                of(KSL) << 6,
                of(ATTACK) << 4 | of(DECAY),
                (15 - of(SUSTAIN)) << 4 | release,
                of(WAVE),
            ];
        }
    }

    fn set_levels(&mut self, heard: &Heard) {
        let r = &mut self.registers;
        for (channel, feedback) in r
            .channels
            .iter_mut()
            .zip([heard.feedback, self.set[FEEDBACK2]])
        {
            *channel = *channel & 1 | ((feedback + 0.5) as u8).min(7) << 1;
        }
        for op in 0..4 {
            let level = self.set[OPERATORS + op * PER_OPERATOR + LEVEL];
            let level = if r.hears(op) {
                level * self.left[0]
            } else {
                level * self.left[1] + heard.modulation + self.table.modulation
            };
            let level = fast::min(fast::max(level, 0.0), LOUDEST);
            r.ops[op][1] = r.ops[op][1] & 0xc0 | (LOUDEST - level + 0.5) as u8;
        }
    }

    fn set_pitch(&mut self, heard: &Heard, swings: bool) {
        let midi = |note: f32| 440.0 * semitones(note - 69.0);
        let own = self.set[FIXED_NOTE];
        // What the node and the hand do to the key, they do to a note that is not the key's too.
        let moved = heard.hz / heard.key;
        let mut hz = match (self.table.fixed, own >= 0.0) {
            (true, _) => midi(12.0 + self.table.note) * moved,
            (_, true) => midi(own + self.table.note) * moved,
            _ => heard.hz * semitones(self.table.note),
        };
        if swings {
            hz *= exp2(heard.vibrato * sin_cycle(self.swing) * (1.0 / 1200.0));
        }
        let second = self.set[SECOND_SEMI] + 0.01 * heard.second_cents;
        let both = [hz, hz * semitones(second)];
        for (k, hz) in both.into_iter().enumerate() {
            self.registers.pitch[k] = number(hz * self.per_hz, &mut self.blocks[k]);
        }
    }
}

/// The F-numbers of an octave, as every player of the time had them: a block goes from a C to the
/// next B. (Its ends are half a semitone further.)
const LOW: f32 = 335.0;
const HIGH: f32 = 670.0;
/// A pitch that moves stays in its block up to a semitone beyond that.
const BEYOND: f32 = 1.06;

/// Block and F-number, as the registers have them, for a pitch in F-numbers of block 0; `block` is
/// the one it was in.
fn number(pitch: f32, block: &mut Option<u32>) -> u16 {
    let within = |block: u32, beyond: f32| {
        let number = pitch / (1 << block) as f32;
        (number >= LOW / beyond || block == 0) && (number < HIGH * beyond || block == 7)
    };
    let held = block.filter(|block| within(*block, BEYOND));
    let to = held.or_else(|| (0..8).find(|block| within(*block, 1.0)));
    let to = to.unwrap_or(7);
    *block = Some(to);
    let number = fast::min(pitch / (1 << to) as f32 + 0.5, 1023.0);
    (to << 10) as u16 | number as u16
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pitch_is_the_nearest_the_chip_has_in_the_block_of_its_octave() {
        let per_hz = (1u32 << 20) as f64 / cubed_opl::NATIVE_RATE;
        let mut worst = 0.0f64;
        for note in 12..=114 {
            let hz = 440.0 * ((note as f64 - 69.0) / 12.0).exp2();
            let (mut block, pitch) = (None, (hz * per_hz) as f32);
            let word = number(pitch, &mut block) as u32;
            let (block, number) = (word >> 10, word & 1023);
            assert_eq!(block, (note as u32 / 12 - 1).min(7), "{note}");
            assert!(number >= 342, "{note}: {number}");
            let played = (number << block) as f64 / per_hz;
            let cents = 1200.0 * (played / hz).log2();
            worst = worst.max(cents.abs());
        }
        // Half a step at a C.
        assert!((1.0..2.6).contains(&worst), "{worst} cents");
    }

    #[test]
    fn a_pitch_that_moves_a_little_stays_in_its_block() {
        let mut block = None;
        number(660.0, &mut block);
        assert_eq!(block, Some(0));
        number(690.0, &mut block);
        assert_eq!(block, Some(0), "a vibrato at a B");
        number(720.0, &mut block);
        assert_eq!(block, Some(1));
        number(650.0, &mut block);
        assert_eq!(block, Some(1), "and back");
        for (pitch, word) in [(0.0, 0), (1e9, 0x1fff), (f32::NAN, 0x1fff)] {
            let word_now = number(pitch, &mut None);
            assert!(word_now == word || pitch.is_nan(), "{pitch}: {word_now}");
        }
    }
}
