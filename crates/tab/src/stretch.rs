//! Some bars of one track, as the text forms of a tab have them.

use cubed_tracker::native::tab::{Fretboard, Play};
use cubed_tracker::native::Note;

use crate::frac::Frac;

/// Ticks of a quarter note in a song of four rows a beat.
pub const QUARTER: u32 = 960;
/// The velocity of a note that says nothing of it.
pub const VELOCITY: u8 = 100;

/// A note of a tab: what a clip's note is, with ticks that go on over many patterns.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TabNote {
    pub tick: u32,
    pub len: u32,
    /// The MIDI key that sounds.
    pub pitch: u8,
    /// 1-127.
    pub vel: u8,
    pub mute: bool,
    pub play: Play,
}

impl TabNote {
    pub fn end(&self) -> u32 {
        self.tick.saturating_add(self.len)
    }
}

impl From<&Note> for TabNote {
    fn from(n: &Note) -> TabNote {
        TabNote {
            tick: n.tick as u32,
            len: n.len as u32,
            pitch: n.pitch,
            vel: n.vel,
            mute: n.mute,
            play: n.play,
        }
    }
}

/// A bar: its number and its metre.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Bar {
    pub number: u32,
    pub beats: u16,
    /// 4 for quarters, 8 for eighths; any whole part of a whole note.
    pub unit: u16,
}

impl Bar {
    pub fn new(number: u32, beats: u16, unit: u16) -> Bar {
        Bar {
            number,
            beats,
            unit: unit.max(1),
        }
    }

    /// The bar of so many ticks, `beat` ticks a beat, in the fewest and largest parts that say
    /// it: 3360 ticks are 7/8. Six eighths and three quarters are the same ticks, and the beat
    /// tells them apart.
    pub fn of_ticks(number: u32, ticks: u32, beat: u32, quarter: u32) -> Bar {
        let whole = 4 * quarter.max(1);
        let compound = beat * 2 == quarter * 3;
        let units = [4, 8, 16, 32, 3, 6, 12, 24, 48];
        let fits = |unit: &u32| (ticks * unit).is_multiple_of(whole) && !(compound && *unit < 8);
        let unit = units.into_iter().find(fits).unwrap_or(whole);
        Bar::new(
            number,
            (ticks as u64 * unit as u64 / whole as u64) as u16,
            unit as u16,
        )
    }

    pub fn length(&self, quarter: u32) -> Frac {
        Frac::new(4 * quarter as i64 * self.beats as i64, self.unit as i64)
    }

    pub fn ticks(&self, quarter: u32) -> u32 {
        self.length(quarter).round().clamp(1, 1 << 24) as u32
    }
}

/// What a tab is written on: the strings and the bars.
#[derive(Clone, Debug, PartialEq)]
pub struct Frame {
    pub fretboard: Fretboard,
    /// Ticks of a quarter note: 240 a row.
    pub quarter: u32,
    /// One after another from tick 0.
    pub bars: Vec<Bar>,
}

impl Default for Frame {
    fn default() -> Frame {
        Frame::new(Fretboard::default(), QUARTER, vec![Bar::new(1, 4, 4)])
    }
}

impl Frame {
    pub fn new(fretboard: Fretboard, quarter: u32, bars: Vec<Bar>) -> Frame {
        Frame {
            fretboard,
            quarter: quarter.max(1),
            bars,
        }
    }

    /// `count` bars of one metre, from `first` on.
    pub fn of_bars(fretboard: Fretboard, first: u32, count: u32, beats: u16, unit: u16) -> Frame {
        let bars = (0..count).map(|i| Bar::new(first + i, beats, unit));
        Frame::new(fretboard, QUARTER, bars.collect())
    }

    pub fn ticks(&self) -> u32 {
        self.bars.iter().map(|b| b.ticks(self.quarter)).sum()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bar_is_named_by_its_ticks() {
        let of = |ticks, beat| {
            let bar = Bar::of_ticks(1, ticks, beat, 960);
            assert_eq!(bar.ticks(960), ticks);
            (bar.beats, bar.unit)
        };
        assert_eq!(of(3840, 960), (4, 4));
        assert_eq!(of(2880, 960), (3, 4));
        assert_eq!(of(2880, 1440), (6, 8));
        assert_eq!(of(3360, 480), (7, 8));
        assert_eq!(of(240, 960), (1, 16));
        assert_eq!(Bar::of_ticks(1, 2400, 720, 720).ticks(720), 2400);
    }
}
