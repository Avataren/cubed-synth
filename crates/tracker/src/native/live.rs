//! The live cell: what a running native song takes as an edit, and how it
//! travels on the mixer's `SongControl::SetCell` wire.
//!
//! The wire's cell (`cubed_mixer::SongCell`) has one effect column and a
//! `period` field that module formats use for other things; a native cell has
//! two columns, a volume that can be `00`, and letters for effects. Both ends
//! of the wire (the player, the engine's edit layer) take the same packing
//! from here, so it is written down once:
//!
//! | `SongCell` field | holds |
//! |---|---|
//! | `pattern` | the pattern's INDEX (not its position in the order list) |
//! | `row`, `channel` | the row, the track |
//! | `note` | 0 none, 255 off, 1..=127 the MIDI note, 128 MIDI 0 |
//! | `instrument` | 0 none, 1..=130 a slot |
//! | `volume`, `period` bit 15 | the volume byte, and whether there is one (`00` is a volume) |
//! | `effect`, `param` | column 1: the ASCII letter `0-9 A-Z` (0 for none) and its byte |
//! | `period` bits 8..=14, 0..=7 | column 2's letter and byte |

use super::cell::{NativeCell, NativeNote};

/// One native cell, as numbers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LiveCell {
    /// 0 none, 255 note off, 1..=127 the MIDI note, 128 MIDI 0 (0 is "none",
    /// so MIDI 0 needs its own byte). 129..=254 are no note.
    pub note: u8,
    /// 0 (blank) ..= 130.
    pub instrument: u8,
    /// `None` is a blank column; `Some(0)` is the text `00`.
    pub volume: Option<u8>,
    /// Column 1's effect letter: ASCII `0-9 A-Z`, or 0 for none.
    pub effect: u8,
    pub param: u8,
    /// Column 2's.
    pub effect2: u8,
    pub param2: u8,
}

/// The fields of a `SongCell` a live cell fills; the wire adds the position
/// (`pattern`, `row`, `channel`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PackedCell {
    pub note: u8,
    pub period: u16,
    pub instrument: u8,
    pub volume: u8,
    pub effect: u8,
    pub param: u8,
}

/// The `period` bit that says the cell has a volume.
const HAS_VOLUME: u16 = 1 << 15;

/// A live cell as `SongCell` fields. Column 2's letter keeps to seven bits
/// (a letter is ASCII), so bit 15 is free for "has a volume".
pub fn pack(cell: &LiveCell) -> PackedCell {
    PackedCell {
        note: cell.note,
        period: cell.param2 as u16
            | ((cell.effect2 & 0x7F) as u16) << 8
            | if cell.volume.is_some() { HAS_VOLUME } else { 0 },
        instrument: cell.instrument,
        volume: cell.volume.unwrap_or(0),
        effect: cell.effect,
        param: cell.param,
    }
}

/// The inverse of [`pack`].
pub fn unpack(cell: &PackedCell) -> LiveCell {
    LiveCell {
        note: cell.note,
        instrument: cell.instrument,
        volume: (cell.period & HAS_VOLUME != 0).then_some(cell.volume),
        effect: cell.effect,
        param: cell.param,
        effect2: ((cell.period >> 8) & 0x7F) as u8,
        param2: cell.period as u8,
    }
}

impl LiveCell {
    pub fn pack(&self) -> PackedCell {
        pack(self)
    }

    pub fn unpack(packed: &PackedCell) -> LiveCell {
        unpack(packed)
    }

    /// The note column as a note.
    pub fn note_value(&self) -> NativeNote {
        match self.note {
            0 | 129..=254 => NativeNote::None,
            255 => NativeNote::Off,
            128 => NativeNote::On(0),
            n => NativeNote::On(n as i32),
        }
    }

    /// The parsed cell this edit means: the same as the cell of the entry
    /// holding the canonical text of these numbers. No allocation.
    pub fn to_cell(&self) -> NativeCell {
        let column = |letter: u8, param: u8| (letter != 0).then_some((letter, param));
        NativeCell::from_parts(
            self.note_value(),
            self.instrument as u16,
            self.volume,
            column(self.effect, self.param),
            column(self.effect2, self.param2),
        )
    }
}
