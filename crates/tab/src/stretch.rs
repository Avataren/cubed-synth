//! Some bars of one track, as the text forms of a tab have them.

use cubed_tracker::native::tab::{Fretboard, Harmonic, Play};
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

/// Semitones from a string to its `partial`th overtone, as the nearest key: 2 is the octave.
pub fn overtone(partial: u8) -> u8 {
    (12.0 * (partial.max(1) as f64).log2()).round() as u8
}

/// The fret over which a finger finds an overtone on an open string, as tabs write it.
pub fn touched_fret(partial: u8) -> Option<&'static str> {
    Some(match partial {
        2 => "12",
        3 => "7",
        4 => "5",
        5 => "4",
        6 => "3",
        7 => "2.7",
        8 => "2.4",
        _ => return None,
    })
}

/// The overtone that a finger over a fret of an open string leaves sounding: any place where a
/// wave of it rests, the lower ones first as they are the louder ones. The string is touched so
/// many frets over where it is stopped.
pub fn overtone_at(fret: f64) -> Option<u8> {
    let mut best: Option<(f64, u8)> = None;
    for partial in 2u8..=12 {
        for rest in 1..partial {
            let place = -12.0 * (1.0 - rest as f64 / partial as f64).log2();
            let off = (place - fret).abs();
            let cost = off + 0.02 * partial as f64;
            if off < 0.4 && best.is_none_or(|b| cost < b.0) {
                best = Some((cost, partial));
            }
        }
    }
    best.map(|b| b.1)
}

/// The fret a note is stopped at, from the capo: of a harmonic that of the string below it.
/// None if its string has no such fret (or it has no string).
pub fn stopped_fret(pitch: u8, play: &Play, fretboard: &Fretboard) -> Option<u8> {
    let up = match play.harmonic {
        Harmonic::None => 0,
        _ => overtone(play.partial),
    };
    fretboard.fret(play.string, pitch.checked_sub(up)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn harmonics_are_where_a_guitarist_finds_them() {
        for (fret, partial) in [
            (12.0, 2),
            (7.0, 3),
            (19.0, 3),
            (5.0, 4),
            (24.0, 4),
            (4.0, 5),
            (3.9, 5),
            (9.0, 5),
            (16.0, 5),
            (3.0, 6),
            (3.2, 6),
            (2.7, 7),
            (2.4, 8),
        ] {
            assert_eq!(overtone_at(fret), Some(partial), "fret {fret}");
        }
        assert_eq!(overtone_at(0.0), None);
        for partial in 2..=8 {
            let fret: f64 = touched_fret(partial).unwrap().parse().unwrap();
            assert_eq!(overtone_at(fret), Some(partial));
        }
        assert_eq!([2, 3, 4, 5].map(overtone), [12, 19, 24, 28]);
    }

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
