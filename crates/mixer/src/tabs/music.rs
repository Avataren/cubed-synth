//! What there is to play, whatever it was read from: a score, or a text with one track.

use cubed_tab::score::{Change, Kind, MasterBar, Score};
use cubed_tab::sound::Sound;
use cubed_tab::tab::Fretboard;
use cubed_tab::{Reading, TabNote};

use crate::midi::MidiBank;
use crate::songs::midi_import::read::BankSound;

/// A tab with its notes in ticks. Bars count from 0.
pub(super) struct Music {
    pub format: &'static str,
    /// It was a text: nothing in it says what plays it.
    pub is_text: bool,
    pub title: String,
    pub artist: String,
    pub copyright: String,
    /// Quarter notes a minute.
    pub tempo: f64,
    /// The ticks of a quarter note.
    pub quarter: u32,
    pub bars: Vec<MasterBar>,
    /// The tick each bar starts at, and the end of the last.
    pub starts: Vec<u32>,
    /// The bars as they are played.
    pub order: Vec<usize>,
    pub parts: Vec<Part>,
    /// What was lost, how often, and the first bar it was in.
    pub lost: Vec<(String, usize, usize)>,
    pub warnings: Vec<String>,
    pub guessed: Vec<String>,
    pub sure: f32,
    /// By how many decibels all of it was made louder, and 0 as a rule.
    pub louder: f32,
}

/// The volume a track of Guitar Pro has when nobody touches it, in most versions.
const USUAL_VOLUME: f32 = 0.8;

/// Makes all parts louder by the same if the loudest of them is under the usual volume. (Some
/// files are mixed very low, and one song saved by three versions is so at three levels.)
fn level(parts: &mut [Part]) -> f32 {
    let heard = parts.iter().filter(|p| !p.notes.is_empty() && !p.mute);
    let each = heard.flat_map(|p| {
        let later = p.changes.iter().filter_map(|(_, change)| match change {
            Change::Volume(v) => Some(*v),
            _ => None,
        });
        later.chain([p.volume])
    });
    let loudest = each.fold(0.0f32, f32::max);
    // (Of one that is all but silent it is meant.)
    if !(0.05..USUAL_VOLUME).contains(&loudest) {
        return 0.0;
    }
    let by = USUAL_VOLUME / loudest;
    for part in parts {
        part.volume = (part.volume * by).min(1.0);
        for (_, change) in &mut part.changes {
            if let Change::Volume(v) = change {
                *v = (*v * by).min(1.0);
            }
        }
    }
    // (Our volumes are the squares of these.)
    40.0 * by.log10()
}

/// A track of it.
pub(super) struct Part {
    /// Its number in the file.
    pub index: usize,
    pub name: String,
    pub kind: Kind,
    pub board: Option<Fretboard>,
    pub program: u8,
    pub bank: u8,
    /// As a MIDI controller has it, 0-1.
    pub volume: f32,
    pub pan: f32,
    pub reverb: f32,
    pub chorus: f32,
    pub mute: bool,
    /// By tick.
    pub notes: Vec<TabNote>,
    /// `(tick, semitones)`, straight lines between.
    pub whammy: Vec<(u32, f32)>,
    pub changes: Vec<(u32, Change)>,
    pub overfull: Vec<(usize, usize)>,
}

/// What a guitar of a text plays, unless somebody says: a clean electric one.
const GUITAR: u8 = 27;
const BASS: u8 = 33;

/// The sound for strings that nobody named one for.
fn program_of(board: &Fretboard) -> u8 {
    // (The thinnest string of a bass is a G or a C; that of any guitar is higher.)
    match board.tuning.first() {
        Some(0..=50) => BASS,
        _ => GUITAR,
    }
}

impl Music {
    /// `quarter`: the ticks of a quarter note.
    pub fn of_score(score: &Score, quarter: u32) -> Music {
        let mut lost = score.lost.0.clone();
        let mut lose = |what: &str, bar: usize| match lost.iter_mut().find(|l| l.0 == what) {
            Some(l) => (l.1, l.2) = (l.1 + 1, l.2.min(bar)),
            None => lost.push((what.to_owned(), 1, bar)),
        };
        // (A song has no place for what is only read.)
        for track in &score.tracks {
            for (bar, voices) in track.bars.iter().enumerate() {
                for beat in voices.iter().flatten() {
                    if !beat.chord.is_empty() {
                        lose("the name of a chord", bar);
                    }
                    if !beat.text.is_empty() {
                        lose("words over the notes", bar);
                    }
                }
            }
        }
        let mut parts = Vec::with_capacity(score.tracks.len());
        for (index, track) in score.tracks.iter().enumerate() {
            let Sound {
                mut notes,
                whammy,
                mut changes,
                overfull,
                lost: more,
            } = score.sound(index, quarter);
            for (what, count, bar) in more.0 {
                match lost.iter_mut().find(|l| l.0 == what) {
                    Some(l) => (l.1, l.2) = (l.1 + count, l.2.min(bar)),
                    None => lost.push((what, count, bar)),
                }
            }
            let all = notes.len();
            notes.retain(|n| n.pitch < 128);
            if notes.len() < all {
                lost.push((
                    "notes above the highest key".to_owned(),
                    all - notes.len(),
                    0,
                ));
            }
            // (A damaged file can have numbers that are none.)
            changes.retain(|(_, change)| match change {
                Change::Volume(v) | Change::Pan(v) => v.is_finite(),
                Change::Program(_) => true,
            });
            let known = |v: f32, or: f32| if v.is_finite() { v } else { or };
            // (Only a fretboard has strings.)
            let board = track.fretboard().filter(|_| track.kind == Kind::Strings);
            let strings = board.as_ref().map_or(0, |b| b.strings());
            for note in notes.iter_mut().filter(|n| n.play.string > strings) {
                note.play.string = 0;
            }
            parts.push(Part {
                index,
                name: track.name.trim().to_owned(),
                kind: track.kind,
                board,
                program: track.program,
                bank: track.bank,
                volume: known(track.volume, 1.0),
                pan: known(track.pan, 0.0),
                reverb: known(track.reverb, 0.0),
                chorus: known(track.chorus, 0.0),
                mute: track.mute,
                notes,
                whammy,
                changes,
                overfull,
            });
        }
        let louder = level(&mut parts);
        Music {
            format: score.format.name(),
            is_text: false,
            title: score.title.trim().to_owned(),
            artist: score.artist.trim().to_owned(),
            copyright: score.copyright.trim().to_owned(),
            tempo: score.tempo,
            quarter,
            starts: score.bar_ticks(quarter),
            order: score.order(),
            bars: score.bars.clone(),
            parts,
            lost,
            warnings: score.warnings.clone(),
            guessed: score.guessed.clone(),
            sure: score.sure,
            louder,
        }
    }

    /// A text: one track, of the bars that it has.
    pub fn of_reading(reading: Reading) -> Music {
        let frame = &reading.frame;
        let bars: Vec<MasterBar> = frame
            .bars
            .iter()
            .map(|b| MasterBar {
                beats: b.beats,
                unit: b.unit,
                ..MasterBar::default()
            })
            .collect();
        let mut starts = vec![0u32];
        for bar in &frame.bars {
            let end = starts[starts.len() - 1].saturating_add(bar.ticks(frame.quarter));
            starts.push(end);
        }
        Music {
            format: match reading.exact {
                true => cubed_tab::score::Format::Exact.name(),
                false => cubed_tab::score::Format::Text.name(),
            },
            is_text: true,
            title: reading.title,
            artist: reading.artist,
            copyright: String::new(),
            tempo: reading.tempo.unwrap_or(120.0),
            quarter: frame.quarter,
            order: (0..bars.len()).collect(),
            bars,
            starts,
            parts: vec![Part {
                index: 0,
                name: String::new(),
                kind: Kind::Strings,
                program: program_of(&frame.fretboard),
                bank: 0,
                board: Some(frame.fretboard.clone()),
                volume: 100.0 / 127.0,
                pan: 0.0,
                reverb: 0.0,
                chorus: 0.0,
                mute: false,
                notes: reading.notes,
                whammy: Vec::new(),
                changes: Vec::new(),
                overfull: Vec::new(),
            }],
            lost: Vec::new(),
            warnings: reading.warnings,
            guessed: reading.guessed,
            sure: reading.sure,
            louder: 0.0,
        }
    }

    pub fn rows_per_quarter(&self) -> u8 {
        (self.quarter / 240).clamp(1, 32) as u8
    }

    /// The bar a tick is in.
    pub fn bar_at(&self, tick: u32) -> usize {
        let bar = self.starts.partition_point(|s| *s <= tick).max(1) - 1;
        bar.min(self.bars.len().saturating_sub(1))
    }
}

impl Part {
    /// What to call it in a sentence.
    pub fn called(&self) -> String {
        match self.name.as_str() {
            "" => format!("track {}", self.index + 1),
            name => name.to_owned(),
        }
    }

    /// The programs it has, by tick, the first at 0.
    pub fn programs(&self) -> Vec<(u32, u8)> {
        let mut out = vec![(0, self.program)];
        for (tick, change) in &self.changes {
            if let Change::Program(program) = change {
                if out[out.len() - 1].1 != *program {
                    out.push((*tick, *program));
                }
            }
        }
        out
    }

    /// The sound of the bank for a program of it.
    pub fn sound(&self, bank: &MidiBank, program: u8) -> Option<BankSound> {
        if self.kind == Kind::Drums {
            let kit = bank.kit(program)?;
            let at = bank.kits().iter().position(|k| std::ptr::eq(k, kit))?;
            return Some(BankSound::Kit(at));
        }
        let sound = bank.program(self.bank, 0, program)?;
        let all = bank.programs().iter();
        let at = all.into_iter().position(|p| std::ptr::eq(p, sound))?;
        Some(BankSound::Program(at))
    }
}
