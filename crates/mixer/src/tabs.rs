//! Guitar tabs as native songs: Guitar Pro files, and tabs in text, with their fretboards and
//! how every note is played. No engine is built and nothing is played.
//!
//! * [`tab_info`] says what is in a file or a text, for a sheet that asks which tracks to take.
//! * [`import_tab`] makes a new song of it, [`song_from_score`] of a score that was read.
//! * [`import_tab_into`] and [`score_into`] make the edit that puts one into an open song.
//!
//! The reading is [`cubed_tab`]'s. What a song needs around the notes (rows, tempo, sounds of the
//! General MIDI bank) is made as [`import_midi`](crate::songs::import_midi) makes it.

mod balance;
mod into;
mod lay;
mod music;
mod new;
mod octave;
mod plan;

use cubed_tab::score::{Kind, Score};
use cubed_tab::{DrawnBar, Frame, Reading};
use cubed_tracker::native::{NativeSong, MAX_TRACKS};
use serde_json::{json, Value};

use self::lay::{Counts, Laid};
use self::music::Music;
use self::plan::Piece;
use crate::midi::{kit_name, MidiBank};
use crate::songs::midi_import::read::{BankSound, Losses};
use crate::songs::midi_import::{rows_per_quarter, sound_name};
use crate::songs::{ImportReport, Lost, Replaced};

/// How a tab is made into a song.
#[derive(Clone, Debug, PartialEq)]
pub struct ImportOptions {
    /// Rows of a quarter note: 2, 3, 4, 6 or 8; the fewest from 4 on that its bars need without.
    /// (An open song has its own.)
    pub rows_per_beat: Option<u8>,
    /// Bars of a pattern at most, 1 to 64; fewer where they pass 256 rows.
    pub bars_per_pattern: u16,
    /// The tracks to take, by [`TabTrackInfo::index`]; all that have notes without.
    pub tracks: Option<Vec<usize>>,
    /// Into an open song: the tab's tempo too.
    pub tempo: bool,
    /// Into an open song: the track to write on, over the notes it has there. New tracks without.
    pub channel: Option<usize>,
    /// The name of a song or of a track that has none in the file.
    pub name: String,
    /// The General MIDI program for a text, which names none.
    pub program: Option<u8>,
    /// Tracks to play an octave lower wherever their strings have the note, by
    /// [`TabTrackInfo::index`]; see [`TabTrackInfo::high`].
    pub octave_down: Vec<usize>,
}

impl Default for ImportOptions {
    fn default() -> ImportOptions {
        ImportOptions {
            rows_per_beat: None,
            bars_per_pattern: 16,
            tracks: None,
            tempo: false,
            channel: None,
            name: String::new(),
            program: None,
            octave_down: Vec::new(),
        }
    }
}

/// What is in a file of tabs.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TabInfo {
    pub format: &'static str,
    pub title: String,
    pub artist: String,
    pub album: String,
    /// Quarter notes a minute at the start.
    pub tempo: f64,
    /// Written, and played with all repeats.
    pub bars: usize,
    pub played: usize,
    pub tracks: Vec<TabTrackInfo>,
    pub warnings: Vec<String>,
    /// What was guessed of a text, in words, and how sure its lengths are (0-1).
    pub guessed: Vec<String>,
    pub sure: f32,
    /// A text as it was read, in the exact form: with this in its place the import makes the
    /// same, and a length that was guessed wrong can be put right in it.
    pub text: Option<String>,
    /// Where the bars of `text` stand in a tab that is drawn, one for each, and nothing for
    /// anything else.
    pub drawn: Vec<DrawnBar>,
    /// What an import will not keep: what, how often, and the number of the first bar it is in.
    /// (What a song has no room for is only known when it is made.)
    pub lost: Vec<(String, usize, usize)>,
    /// As in [`TabReport`].
    pub louder: f32,
}

/// One track of a file.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TabTrackInfo {
    /// For [`ImportOptions::tracks`].
    pub index: usize,
    pub name: String,
    /// `strings`, `drums` or `other`.
    pub kind: &'static str,
    /// The open strings, the thinnest first; none for a track without a fretboard.
    pub tuning: Vec<u8>,
    pub capo: u8,
    pub frets: u8,
    pub program: u8,
    pub notes: usize,
    /// The keys it goes from and to.
    pub lowest: u8,
    pub highest: u8,
    /// A bass that hardly ever plays in its lowest octave: many files have it an octave higher
    /// than it sounds in the song, and [`ImportOptions::octave_down`] puts that right.
    pub high: bool,
    /// By how many decibels an import of all tracks makes it softer: a bass that is mixed far
    /// over the guitars.
    pub softer: f32,
}

/// What an import made, and what it could not keep.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TabReport {
    /// As of a MIDI file.
    pub import: ImportReport,
    pub format: &'static str,
    /// The tracks of the song that were written, by channel, and what they are called.
    pub tracks: Vec<usize>,
    pub names: Vec<String>,
    /// How many of them have a fretboard.
    pub fretboards: usize,
    /// In sentences.
    pub warnings: Vec<String>,
    pub guessed: Vec<String>,
    pub sure: f32,
    /// A file that was mixed very low is louder by so many decibels, all its tracks alike.
    pub louder: f32,
    /// The basses that were mixed far over the guitars, and by how many decibels they are softer
    /// than that.
    pub softer: Vec<(String, f32)>,
}

/// A tab as a new song.
#[derive(Clone, Debug)]
pub struct Imported {
    pub song: NativeSong,
    pub report: TabReport,
}

/// What was read of some bytes.
enum Source {
    Score(Box<Score>),
    Text(Box<Reading>),
}

impl Source {
    /// The error is for a person.
    fn read(bytes: &[u8], quarter: u32) -> Result<Source, String> {
        if cubed_tab::gp::is_it(bytes) {
            return Ok(Source::Score(Box::new(cubed_tab::gp::read(bytes)?)));
        }
        if bytes.contains(&0) {
            return Err("this is neither a Guitar Pro file nor a text".to_owned());
        }
        let frame = Frame {
            quarter,
            ..Frame::default()
        };
        // (Texts from the web are not always UTF-8.)
        let text = match std::str::from_utf8(bytes) {
            Ok(text) => text.trim_start_matches('\u{feff}').to_owned(),
            Err(_) => bytes.iter().map(|b| *b as char).collect(),
        };
        let reading = cubed_tab::read_text(&text, &frame).map_err(|e| e.to_string())?;
        Ok(Source::Text(Box::new(reading)))
    }

    fn music(self, quarter: u32) -> Music {
        match self {
            Source::Score(score) => Music::of_score(&score, quarter),
            Source::Text(reading) => Music::of_reading(*reading),
        }
    }
}

const QUARTER_ROWS: u8 = 4;

/// What is in a Guitar Pro file or a tab in text.
pub fn tab_info(bytes: &[u8]) -> Result<TabInfo, String> {
    let quarter = QUARTER_ROWS as u32 * 240;
    let source = Source::read(bytes, quarter)?;
    let (mut album, mut text, mut drawn) = (String::new(), None, Vec::new());
    match &source {
        Source::Score(score) => album.clone_from(&score.album),
        Source::Text(r) => {
            text = Some(r.exact_text());
            drawn.clone_from(&r.drawn);
        }
    }
    let music = source.music(quarter);
    let softer = balance::too_loud(&music.parts.iter().collect::<Vec<_>>());
    let tracks = music.parts.iter().enumerate().map(|(at, part)| {
        let keys = || part.notes.iter().map(|n| n.pitch);
        TabTrackInfo {
            index: part.index,
            name: part.name.clone(),
            kind: match part.kind {
                Kind::Strings => "strings",
                Kind::Drums => "drums",
                Kind::Other => "other",
            },
            tuning: part.board.as_ref().map_or(vec![], |b| b.tuning.clone()),
            capo: part.board.as_ref().map_or(0, |b| b.capo),
            frets: part.board.as_ref().map_or(0, |b| b.frets),
            program: part.program,
            notes: part.notes.len(),
            lowest: keys().min().unwrap_or(0),
            highest: keys().max().unwrap_or(0),
            high: octave::is_high(part),
            softer: softer.iter().find(|s| s.0 == at).map_or(0.0, |s| s.1),
        }
    });
    let lost = music
        .lost
        .iter()
        .map(|(what, n, bar)| (what.clone(), *n, bar + 1));
    Ok(TabInfo {
        format: music.format,
        lost: lost.collect(),
        louder: music.louder,
        album,
        tempo: music.tempo,
        bars: music.bars.len(),
        played: music.order.len(),
        tracks: tracks.collect(),
        warnings: music.sentences(None),
        guessed: music.guessed.clone(),
        sure: music.sure,
        text,
        drawn,
        title: music.title,
        artist: music.artist,
    })
}

/// A Guitar Pro file or a tab in text as a new song.
pub fn import_tab(bytes: &[u8], options: &ImportOptions) -> Result<Imported, String> {
    let quarter = check(options)?.unwrap_or(QUARTER_ROWS) as u32 * 240;
    match Source::read(bytes, quarter)? {
        Source::Score(score) => song_from_score(&score, options),
        text => new_song(text.music(quarter), options),
    }
}

/// A score as a new song: a track for each of its tracks, a pattern for each stretch of bars
/// that is played in one go, and the repeats in the order list.
pub fn song_from_score(score: &Score, options: &ImportOptions) -> Result<Imported, String> {
    let rows = check(options)?;
    let rows = rows.unwrap_or_else(|| plan::rows_per_quarter(&score.bars));
    new_song(Music::of_score(score, rows as u32 * 240), options)
}

fn new_song(mut music: Music, options: &ImportOptions) -> Result<Imported, String> {
    let (parts, warnings) = chosen(&mut music, options)?;
    let softer = balance(&mut music, &parts);
    let mut made = new::song(&music, &parts, options, MidiBank::general_midi())?;
    made.report.warnings.extend(warnings);
    made.report.softer = softer;
    Ok(made)
}

/// The edit that puts a Guitar Pro file or a tab in text into an open song from a row on: one
/// `batch` for `NativeDoc::apply`, so one undo step, all or nothing. `at`: position of the order
/// list, row. As [`import_midi_into`](crate::songs::import_midi_into), but that repeats are
/// written out, and that it can go on a track that is there ([`ImportOptions::channel`]).
pub fn import_tab_into(
    song: &NativeSong,
    bytes: &[u8],
    at: (usize, usize),
    options: &ImportOptions,
) -> Result<(Value, TabReport), String> {
    check(options)?;
    let quarter = rows_per_quarter(song) as u32 * 240;
    let music = Source::read(bytes, quarter)?.music(quarter);
    into_song(song, music, at, options)
}

/// The edit that puts a score into an open song: see [`import_tab_into`].
pub fn score_into(
    song: &NativeSong,
    score: &Score,
    at: (usize, usize),
    options: &ImportOptions,
) -> Result<(Value, TabReport), String> {
    check(options)?;
    let quarter = rows_per_quarter(song) as u32 * 240;
    into_song(song, Music::of_score(score, quarter), at, options)
}

fn into_song(
    song: &NativeSong,
    mut music: Music,
    at: (usize, usize),
    options: &ImportOptions,
) -> Result<(Value, TabReport), String> {
    let (parts, warnings) = chosen(&mut music, options)?;
    let softer = match options.channel {
        Some(_) => Vec::new(), // (A track that is there keeps its level.)
        None => balance(&mut music, &parts),
    };
    let bank = MidiBank::general_midi();
    let (batch, mut report) = into::batch(song, &music, &parts, at, options, bank)?;
    report.warnings.extend(warnings);
    report.softer = softer;
    Ok((batch, report))
}

/// The rows that were asked for, if any were.
fn check(options: &ImportOptions) -> Result<Option<u8>, String> {
    if !(1..=64).contains(&options.bars_per_pattern) {
        return Err(format!(
            "a pattern has 1 to 64 bars, not {}",
            options.bars_per_pattern
        ));
    }
    if options.program.is_some_and(|p| p > 127) {
        return Err("a program of General MIDI is 0 to 127".to_owned());
    }
    let rows = options.rows_per_beat;
    rows.map(crate::songs::midi_import::check_rows)
        .transpose()?;
    Ok(rows)
}

/// The parts the options ask for, by their places; and what to say of those left out.
fn chosen(music: &mut Music, options: &ImportOptions) -> Result<(Vec<usize>, Vec<String>), String> {
    let count = music.parts.len();
    if let Some(program) = options.program.filter(|_| music.is_text) {
        music.parts.iter_mut().for_each(|p| p.program = program);
    }
    let named = options.tracks.iter().flatten().chain(&options.octave_down);
    if let Some(i) = named.into_iter().find(|i| **i >= count) {
        return Err(format!("the tab has no track {i} ({count}, from 0)"));
    }
    for (_, part) in
        (music.parts.iter_mut().enumerate()).filter(|(i, _)| options.octave_down.contains(i))
    {
        octave::down(part);
    }
    let wanted = |i: &usize| options.tracks.as_ref().is_none_or(|t| t.contains(i));
    let with_notes = (0..count).filter(|i| !music.parts[*i].notes.is_empty());
    let mut parts: Vec<usize> = with_notes.filter(wanted).collect();
    if parts.is_empty() {
        return Err("there are no notes to import".to_owned());
    }
    let mut warnings = Vec::new();
    if parts.len() > MAX_TRACKS {
        // Those with the fewest notes stay behind.
        let mut by_notes = parts.clone();
        by_notes.sort_by_key(|i| std::cmp::Reverse(music.parts[*i].notes.len()));
        let out = by_notes.split_off(MAX_TRACKS);
        parts.retain(|i| !out.contains(i));
        let names: Vec<String> = out.iter().map(|i| music.parts[*i].called()).collect();
        warnings.push(format!(
            "A song has {MAX_TRACKS} tracks at most. Left out: {}.",
            names.join(", ")
        ));
    }
    Ok((parts, warnings))
}

/// Brings the basses among `parts` down to the guitars; what was done, by name.
fn balance(music: &mut Music, parts: &[usize]) -> Vec<(String, f32)> {
    let taken: Vec<_> = parts.iter().map(|i| &music.parts[*i]).collect();
    let softer = balance::too_loud(&taken);
    let one = |(at, by): (usize, f32)| {
        let part = &mut music.parts[parts[at]];
        balance::soften(part, by);
        (part.called(), by)
    };
    softer.into_iter().map(one).collect()
}

/// The sounds the tracks play, each once.
fn sounds(laid: &[Laid]) -> Vec<BankSound> {
    let mut out = Vec::new();
    for sound in laid.iter().flat_map(Laid::sounds) {
        if !out.contains(&sound) {
            out.push(sound);
        }
    }
    out
}

/// What the tracks are called: as in the file, else as their sound.
fn names(music: &Music, laid: &[Laid], bank: &MidiBank) -> Vec<String> {
    let name = |l: &Laid| {
        let part = &music.parts[l.part];
        match part.name.as_str() {
            "" => match l.sounds().first() {
                Some(sound) => sound_name(bank, *sound),
                None => part.called(),
            },
            name => name.to_owned(),
        }
    };
    laid.iter().map(name).collect()
}

/// Tempos that a song can not have, of those the plan found.
fn out_of_range(music: &Music, losses: &Losses, pieces: &[Piece], counts: &mut Counts) {
    for (what, count, tick) in losses.iter() {
        let piece = pieces.partition_point(|p| p.start <= tick).max(1) - 1;
        let bar = pieces.get(piece).map_or(0, |p| p.bar);
        counts.lose(&what.text(), count, bar.min(music.bars.len()));
    }
}

/// `Bar 12 of Lead is longer ..`, `Bars 3, 5-7 and 9 of ..`.
fn bars(list: &[usize]) -> String {
    let mut runs: Vec<(usize, usize)> = Vec::new();
    for bar in list {
        match runs.last_mut().filter(|r| r.1 + 1 == *bar) {
            Some(run) => run.1 = *bar,
            None => runs.push((*bar, *bar)),
        }
    }
    let one = |r: &(usize, usize)| match r {
        (a, b) if a == b => (a + 1).to_string(),
        (a, b) => format!("{}-{}", a + 1, b + 1),
    };
    const MOST: usize = 12;
    let more = runs.len().saturating_sub(MOST);
    let mut texts: Vec<String> = runs.iter().take(MOST).map(one).collect();
    if more > 0 {
        texts.push(format!("{more} more"));
    }
    let last = texts.pop().unwrap_or_default();
    match (list.len(), texts.is_empty()) {
        (1, _) => format!("Bar {last}"),
        (_, true) => format!("Bars {last}"),
        _ => format!("Bars {} and {last}", texts.join(", ")),
    }
}

impl Music {
    /// What is to be said of the file and of some of its tracks (of all without).
    fn sentences(&self, parts: Option<&[usize]>) -> Vec<String> {
        let mut out = self.warnings.clone();
        for (i, part) in self.parts.iter().enumerate() {
            if parts.is_some_and(|p| !p.contains(&i)) {
                continue;
            }
            let name = part.called();
            if !part.overfull.is_empty() {
                let list: Vec<usize> = part.overfull.iter().map(|o| o.0).collect();
                let (is, metre) = match list.len() {
                    1 => ("is", "its metre"),
                    _ => ("are", "their metre"),
                };
                let left = match part.overfull.iter().map(|o| o.1).sum::<usize>() {
                    1 => "1 note was".to_owned(),
                    n => format!("{n} notes were"),
                };
                out.push(format!(
                    "{} of {name} {is} longer than {metre}: {left} left out.",
                    bars(&list)
                ));
            }
            if part.mute {
                out.push(format!(
                    "{name} is muted in the file: its volume is 0 here."
                ));
            }
        }
        out
    }
}

/// What a report says of the notes and the losses. `place`: the position in the order list and
/// the row of a bar.
fn report(
    music: &Music,
    parts: &[usize],
    laid: &[Laid],
    bank: &MidiBank,
    counts: Counts,
    place: impl Fn(usize) -> Option<(usize, usize)>,
) -> TabReport {
    let mut lost: Vec<(String, usize, usize)> = music.lost.clone();
    for (what, count, bar) in counts.lost {
        match lost.iter_mut().find(|l| l.0 == what) {
            Some(l) => (l.1, l.2) = (l.1 + count, l.2.min(bar)),
            None => lost.push((what, count, bar)),
        }
    }
    let mut replaced: Vec<Replaced> = Vec::new();
    let mut silent = 0;
    for part in parts.iter().map(|p| &music.parts[*p]) {
        for (_, program) in part.programs() {
            let got = part.sound(bank, program);
            let one = match got {
                Some(BankSound::Kit(i)) if bank.kits()[i].program != program => Replaced {
                    program,
                    bank: (part.bank, 0),
                    wanted: format!("Drum kit {program}"),
                    got: kit_name(&bank.kits()[i]),
                },
                Some(BankSound::Program(i)) if bank.programs()[i].program != program => Replaced {
                    program,
                    bank: (part.bank, 0),
                    wanted: cubed_midi::gm::program_name(program).to_owned(),
                    got: bank.programs()[i].name.clone(),
                },
                _ => continue,
            };
            if !replaced.contains(&one) {
                replaced.push(one);
            }
        }
        if let Some(BankSound::Kit(i)) = part.sound(bank, part.program) {
            let kit = &bank.kits()[i];
            let missing = part.notes.iter().filter(|n| kit.drum(n.pitch).is_none());
            silent += missing.count();
        }
    }
    if silent > 0 {
        lost.push(("drums without a sound".to_owned(), silent, 0));
    }
    let overfull = |p: &usize| music.parts[*p].overfull.iter().map(|o| o.1).sum::<usize>();
    let left_out: usize = parts.iter().map(overfull).sum();
    let lost = lost.into_iter().map(|(what, count, bar)| Lost {
        what,
        count,
        at: place(bar),
    });
    TabReport {
        import: ImportReport {
            title: music.title.clone(),
            tracks: laid.len(),
            notes: laid.iter().map(Laid::notes).sum(),
            lanes: laid.iter().map(|l| l.lanes().count()).sum(),
            points: laid
                .iter()
                .flat_map(Laid::lanes)
                .map(|l| l.points.len())
                .sum(),
            shortened: counts.shortened,
            dropped: counts.dropped + left_out,
            lost: lost.collect(),
            replaced,
            ..ImportReport::default()
        },
        format: music.format,
        fretboards: laid
            .iter()
            .filter(|l| music.parts[l.part].board.is_some())
            .count(),
        warnings: music.sentences(Some(parts)),
        guessed: music.guessed.clone(),
        sure: music.sure,
        louder: music.louder,
        ..TabReport::default()
    }
}

impl TabInfo {
    /// `{format, title, artist, album, tempo, bars, played, tracks, warnings, guessed, sure, louder,
    /// lost}` with `lost`: `[{what, count, bar}]`, bars from 1,
    /// for a text also `text`, and for one that is drawn `drawn`: `[{bar, line, columns, sure}]`,
    /// the line of the bar's first string from 1, and where in it its notes stand, in letters from
    /// 0. There is a column for each beat with notes of that bar in `text`.
    pub fn to_json(&self) -> Value {
        let mut v = json!({
            "format": self.format,
            "title": self.title,
            "artist": self.artist,
            "album": self.album,
            "tempo": self.tempo,
            "bars": self.bars,
            "played": self.played,
            "tracks": self.tracks.iter().map(TabTrackInfo::to_json).collect::<Vec<_>>(),
            "warnings": self.warnings,
            "guessed": self.guessed,
            "sure": hundredths(self.sure),
            "louder": hundredths(self.louder),
        });
        let lost = self.lost.iter();
        let lost = lost.map(|(what, n, bar)| json!({"what": what, "count": n, "bar": bar}));
        v["lost"] = lost.collect();
        if let Some(text) = &self.text {
            v["text"] = json!(text);
        }
        if !self.drawn.is_empty() {
            let bar = |b: &DrawnBar| {
                json!({
                    "bar": b.bar,
                    "line": b.line,
                    "columns": b.columns,
                    "sure": hundredths(b.sure),
                })
            };
            v["drawn"] = self.drawn.iter().map(bar).collect();
        }
        v
    }
}

impl TabTrackInfo {
    /// `{index, name, kind, strings, tuning, capo, frets, program, notes, lowest, highest, high,
    /// softer}`.
    pub fn to_json(&self) -> Value {
        json!({
            "index": self.index,
            "name": self.name,
            "kind": self.kind,
            "strings": self.tuning.len(),
            "tuning": self.tuning,
            "capo": self.capo,
            "frets": self.frets,
            "program": self.program,
            "notes": self.notes,
            "lowest": self.lowest,
            "highest": self.highest,
            "high": self.high,
            "softer": hundredths(self.softer),
        })
    }
}

impl TabReport {
    /// The keys of [`ImportReport::to_json`], and `format`, `channels` (the tracks that were
    /// written), `names`, `fretboards`, `warnings`, `guessed`, `sure`, `louder` and `softer`:
    /// `[{name, db}]`.
    pub fn to_json(&self) -> Value {
        let mut v = self.import.to_json();
        v["format"] = json!(self.format);
        v["channels"] = json!(self.tracks);
        v["names"] = json!(self.names);
        v["fretboards"] = json!(self.fretboards);
        v["warnings"] = json!(self.warnings);
        v["guessed"] = json!(self.guessed);
        v["sure"] = json!(hundredths(self.sure));
        v["louder"] = json!(hundredths(self.louder));
        let softer = self.softer.iter();
        let softer = softer.map(|(name, by)| json!({ "name": name, "db": hundredths(*by) }));
        v["softer"] = softer.collect();
        v
    }
}

fn hundredths(x: f32) -> f64 {
    (x as f64 * 100.0).round() / 100.0
}
