//! What a file of tabs holds: bars, tracks, voices, beats and notes, as musicians write them.
//! [`Score::sound`] makes the notes of a track of it as they sound.

use cubed_tracker::native::tab::{Fretboard, Play, Reach, MAX_STRINGS};

use crate::frac::Frac;
use crate::stretch::{Bar, Frame};

/// Where a score comes from.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Format {
    GuitarPro3,
    GuitarPro4,
    #[default]
    GuitarPro5,
    /// `.gpx`
    GuitarPro6,
    /// `.gp`: Guitar Pro 7 and 8.
    GuitarPro7,
    /// The exact text form.
    Exact,
    /// A tab as people type it.
    Text,
}

impl Format {
    pub fn name(self) -> &'static str {
        match self {
            Format::GuitarPro3 => "Guitar Pro 3",
            Format::GuitarPro4 => "Guitar Pro 4",
            Format::GuitarPro5 => "Guitar Pro 5",
            Format::GuitarPro6 => "Guitar Pro 6",
            Format::GuitarPro7 => "Guitar Pro 7",
            Format::Exact => "Tab as text, exact",
            Format::Text => "Tab as text",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Score {
    pub format: Format,
    pub title: String,
    pub subtitle: String,
    pub artist: String,
    pub album: String,
    pub copyright: String,
    /// Quarter notes a minute at the start.
    pub tempo: f64,
    pub bars: Vec<MasterBar>,
    pub tracks: Vec<Track>,
    /// What of the file is not in here.
    pub lost: Lost,
    /// What is odd in the file.
    pub warnings: Vec<String>,
    /// What was guessed (of a text).
    pub guessed: Vec<String>,
    /// How sure the lengths are, 0-1: 1 for a file that says them.
    pub sure: f32,
}

/// Things a reader met and could not keep, each with how often and the bar it was first in.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Lost(pub Vec<(String, usize, usize)>);

impl Lost {
    /// `bar` counts from 0.
    pub fn add(&mut self, what: &str, bar: usize) {
        match self.0.iter_mut().find(|l| l.0 == what) {
            Some(l) => {
                l.1 += 1;
                l.2 = l.2.min(bar);
            }
            None => self.0.push((what.to_owned(), 1, bar)),
        }
    }
}

/// How pairs of short notes are played.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Feel {
    #[default]
    Straight,
    /// Two eighths as a triplet's quarter and eighth, or two sixteenths so.
    Triplet(Pair),
    /// The first one dotted.
    Dotted(Pair),
    /// The second one dotted.
    Scottish(Pair),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pair {
    Eighths,
    Sixteenths,
}

/// A place that playing goes to, or a command to go there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sign {
    Coda,
    DoubleCoda,
    Segno,
    SegnoSegno,
    Fine,
    /// On to the coda, once the music has gone back.
    DaCoda,
    DaDoubleCoda,
    /// Back to the start, or to a sign, and from there to an end.
    Back {
        to: Target,
        until: Until,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    Start,
    Segno,
    SegnoSegno,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Until {
    End,
    Fine,
    Coda,
    DoubleCoda,
}

/// A change of the tempo inside a bar.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TempoChange {
    /// Quarters from the bar's start.
    pub at: Frac,
    /// Quarters a minute.
    pub bpm: f64,
    /// It goes evenly from here to the next change.
    pub glides: bool,
}

/// What all tracks have in common in a bar.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MasterBar {
    pub beats: u16,
    pub unit: u16,
    /// Its length in quarters where that is not the metre's: a pickup.
    pub short: Option<Frac>,
    pub repeat_open: bool,
    /// How often the bars from the last open repeat on are played, 0 where none ends.
    pub repeat_times: u8,
    /// The times it is played in, a bit each from the lowest; 0: every time.
    pub endings: u32,
    pub signs: Vec<Sign>,
    /// The name of what begins here.
    pub section: String,
    pub feel: Feel,
    pub tempos: Vec<TempoChange>,
}

impl MasterBar {
    /// In quarters.
    pub fn length(&self) -> Frac {
        self.short
            .unwrap_or_else(|| Frac::new(4 * self.beats as i64, self.unit.max(1) as i64))
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Kind {
    /// It has a fretboard.
    #[default]
    Strings,
    /// The pitches are drums of General MIDI.
    Drums,
    /// A piano, a voice: just pitches.
    Other,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Track {
    pub name: String,
    pub kind: Kind,
    /// The keys of the open strings, the thinnest first.
    pub tuning: Vec<u8>,
    pub capo: u8,
    pub frets: u8,
    /// Of General MIDI, 0-127, and its bank.
    pub program: u8,
    pub bank: u8,
    /// 0-15, and the port it is on.
    pub channel: u8,
    pub port: u8,
    /// 0-1, as a MIDI controller has it; and -1 to 1.
    pub volume: f32,
    pub pan: f32,
    /// 0-1.
    pub reverb: f32,
    pub chorus: f32,
    pub mute: bool,
    pub solo: bool,
    /// For each bar its voices.
    pub bars: Vec<Vec<Voice>>,
}

impl Track {
    /// What its notes are fingered on; none for a track without strings.
    pub fn fretboard(&self) -> Option<Fretboard> {
        if self.kind != Kind::Strings || self.tuning.len() > MAX_STRINGS {
            return None;
        }
        // (As many as are used, whatever the file says.)
        let notes = self.bars.iter().flatten().flatten().flat_map(|b| &b.notes);
        let used = notes.map(|n| n.fret).max().unwrap_or(0);
        let frets = self.frets.max(used.saturating_add(self.capo));
        let frets = frets.clamp(12, cubed_tracker::native::tab::MAX_FRET);
        Fretboard::new(self.tuning.clone(), self.capo.min(24), frets).ok()
    }
}

/// Beats one after another from a bar's start.
pub type Voice = Vec<Beat>;

/// How a length is written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Value {
    /// The part of a whole note: 1, 2, 4 ... 256.
    pub part: u16,
    pub dots: u8,
    /// So many in the time of so many; 1 and 1 for none.
    pub tuplet: (u8, u8),
}

impl Default for Value {
    fn default() -> Value {
        Value {
            part: 4,
            dots: 0,
            tuplet: (1, 1),
        }
    }
}

impl Value {
    /// In quarters.
    pub fn length(&self) -> Frac {
        let dots = match self.dots {
            0 => Frac::whole(1),
            1 => Frac::new(3, 2),
            _ => Frac::new(7, 4),
        };
        let (count, time) = (self.tuplet.0.max(1), self.tuplet.1.max(1));
        Frac::new(4, self.part.max(1) as i64) * dots * Frac::new(time as i64, count as i64)
    }
}

/// Whether a beat is a grace note's.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Grace {
    #[default]
    None,
    /// It takes its time from the beat before it.
    Before,
    /// It takes it from the beat it leads to.
    OnBeat,
}

/// Notes that begin together, or a rest.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Beat {
    pub value: Value,
    pub grace: Grace,
    /// Empty for a rest.
    pub notes: Vec<Note>,
    pub text: String,
    /// The name of the chord over it.
    pub chord: String,
    /// The whammy bar: `(where in the beat 0-1, cents)`, straight lines between.
    pub whammy: Vec<(f32, f32)>,
    pub changes: Vec<Change>,
}

/// Something of the track that is another from a beat on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Change {
    /// 0-1.
    Volume(f32),
    /// -1 to 1.
    Pan(f32),
    Program(u8),
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Note {
    /// Counted from the capo. (Of a harmonic: where the string is stopped.)
    pub fret: u8,
    /// The key that sounds.
    pub pitch: u8,
    /// 1-127, accents and ghost notes in it.
    pub vel: u8,
    /// It goes on with the note before on its string.
    pub tie: bool,
    pub play: Play,
    /// How the next note on its string is reached from it.
    pub leads: Reach,
}

impl Score {
    /// The bars with their numbers and metres.
    pub fn bar_list(&self, quarter: u32) -> Vec<Bar> {
        let bars = self.bars.iter().enumerate();
        bars.map(|(i, b)| {
            let number = i as u32 + 1;
            match b.short {
                Some(short) => {
                    let ticks = (short * Frac::whole(quarter as i64)).round().max(1);
                    Bar::of_ticks(number, ticks as u32, quarter, quarter)
                }
                None => Bar::new(number, b.beats.max(1), b.unit),
            }
        })
        .collect()
    }

    /// What the notes of a track are written on, for its text.
    pub fn frame(&self, track: usize, quarter: u32) -> Option<Frame> {
        let board = self.tracks.get(track)?.fretboard()?;
        Some(Frame::new(board, quarter, self.bar_list(quarter)))
    }

    /// The first tick of each bar, and the end of the last.
    pub fn bar_ticks(&self, quarter: u32) -> Vec<u32> {
        let mut at = Frac::ZERO;
        let mut out = vec![0];
        for bar in &self.bars {
            // (A bar is a whole number of ticks.)
            let ticks = (bar.length() * Frac::whole(quarter as i64)).round();
            at = at + Frac::whole(ticks.max(1));
            out.push(at.round().clamp(0, u32::MAX as i64) as u32);
        }
        out
    }
}
