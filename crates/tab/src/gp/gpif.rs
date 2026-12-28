//! `score.gpif`, the score of Guitar Pro 6 (`.gpx`), 7 and 8 (`.gp`): XML in which bars, voices,
//! beats, notes and rhythms are lists of their own, and each names those in it by their ids. What
//! is the same twice may be there once.

use std::collections::HashMap;

use cubed_tracker::native::tab::{
    Damp, Harmonic, Mark, Play, Reach, Shake, SlideIn, SlideOut, Strike, Stroke,
};

use super::binary::strum;
use super::shape;
use super::xml::Node;
use crate::frac::Frac;
use crate::score::{
    Beat, Change, Feel, Format, Grace, Kind, MasterBar, Note, Pair, Score, Sign, Target,
    TempoChange, Track, Until, Value,
};

const MOST_BARS: usize = 4096;
const MOST_STAVES: usize = 512;
/// Of tempo, volume and the like, in one track.
const MOST_CHANGES: usize = 4096;
/// Beats and notes together, each as often as it is named.
const MOST_BEATS: usize = 1 << 20;

pub(super) fn read(text: &str, six: bool) -> Result<Score, String> {
    let root = Node::root(text).filter(|n| n.name == "GPIF");
    let root = root.ok_or("the score in this file is damaged")?;
    let mut r = Reader {
        score: Score {
            format: match six {
                true => Format::GuitarPro6,
                false => Format::GuitarPro7,
            },
            tempo: 120.0,
            sure: 1.0,
            ..Score::default()
        },
        ..Reader::default()
    };
    // The lists stand in no order that would help.
    let mut bars_of = Vec::new();
    let mut pickup = false;
    let mut order = Vec::new();
    let mut tracks = HashMap::new();
    let mut tempos = Vec::new();
    for part in root.children() {
        match part.name {
            "Score" => r.head(&part),
            "MasterTrack" => {
                pickup = part.child("Anacrusis").is_some();
                order = part.child("Tracks").map_or(vec![], |t| t.words().collect());
                if let Some(list) = part.child("Automations") {
                    tempos = automations(&list);
                }
            }
            "Tracks" => {
                for t in part.children().filter(|t| t.name == "Track") {
                    if let (Some(id), true) = (t.attribute("id"), tracks.len() < MOST_STAVES) {
                        tracks.insert(id, Staves::read(&t, &mut r.score));
                    }
                }
            }
            "MasterBars" => {
                for bar in part.children().filter(|t| t.name == "MasterBar") {
                    if r.score.bars.len() == MOST_BARS {
                        return Err(format!("the score has more than {MOST_BARS} bars"));
                    }
                    let i = r.score.bars.len();
                    let bars = bar.child("Bars").map(|b| b.words().take(MOST_STAVES));
                    bars_of.push(bars.map_or(vec![], |b| b.collect::<Vec<_>>()));
                    let bar = r.master_bar(&bar, i);
                    r.score.bars.push(bar);
                }
            }
            "Bars" => r.bars = lists(&part, "Voices"),
            "Voices" => r.voices = lists(&part, "Beats"),
            "Beats" => r.beats = by_id(&part, OneBeat::read),
            "Notes" => r.notes = by_id(&part, OneNote::read),
            "Rhythms" => r.rhythms = by_id(&part, rhythm),
            _ => {}
        }
    }
    if r.score.bars.is_empty() {
        return Err("there are no bars in this score".to_owned());
    }
    let mut staves: Vec<Staves> = Vec::new();
    for id in &order {
        staves.extend(tracks.remove(id));
    }
    if staves.is_empty() {
        return Err("there are no tracks in this score".to_owned());
    }
    r.tempos(&tempos);
    let mut most = MOST_BEATS;
    let mut free = vec![Frac::ZERO; bars_of.len()];
    for (bar, ids) in bars_of.iter().enumerate() {
        r.bar = bar;
        let mut ids = ids.iter();
        for track in &mut staves {
            let mut voices = Vec::new();
            for staff in 0..track.staves.len() {
                let Some(id) = ids.next() else { break };
                if *id == "-1" {
                    // (One stands for all staves of the track.)
                    break;
                }
                r.staff(id, track, staff, &mut voices, &mut most)?;
            }
            for voice in &voices {
                let beats = voice.iter().filter(|b: &&Beat| b.grace == Grace::None);
                let length = beats.fold(Frac::ZERO, |at, b| at + b.value.length());
                free[bar] = free[bar].max(length);
            }
            track.track.bars.push(voices);
        }
    }
    // A pickup is as long as what is in it, and so is a bar without a metre.
    for (i, bar) in r.score.bars.iter_mut().enumerate() {
        let short = i == 0 && pickup && free[i] < bar.length();
        let long = r.free.contains(&i) && free[i] > bar.length();
        if (short || long) && free[i] > Frac::ZERO && free[i] < Frac::whole(256) {
            bar.short = Some(free[i]);
        }
    }
    for staves in staves {
        let mut track = staves.track;
        settle(&mut track, &staves.changes, &r.score);
        r.score.tracks.push(track);
    }
    on_beats(&mut r.score);
    Ok(r.score)
}

type Ids<'a> = HashMap<&'a str, Vec<&'a str>>;

#[derive(Default)]
struct Reader<'a> {
    score: Score,
    bars: Ids<'a>,
    voices: Ids<'a>,
    beats: HashMap<&'a str, OneBeat<'a>>,
    notes: HashMap<&'a str, OneNote>,
    rhythms: HashMap<&'a str, Value>,
    /// The bars without a metre.
    free: Vec<usize>,
    bar: usize,
}

fn by_id<'a, T>(part: &Node<'a>, read: impl Fn(&Node<'a>) -> T) -> HashMap<&'a str, T> {
    let items = part.children();
    items
        .filter_map(|n| Some((n.attribute("id")?, read(&n))))
        .collect()
}

/// For each element of a list the ids in its child with a name.
fn lists<'a>(part: &Node<'a>, name: &str) -> Ids<'a> {
    by_id(part, |n| {
        n.child(name).map_or(vec![], |c| c.words().collect())
    })
}

fn number<T: std::str::FromStr>(node: Option<Node>) -> Option<T> {
    node?.plain().parse().ok()
}

fn finite(node: Option<Node>) -> Option<f64> {
    number::<f64>(node).filter(|n| n.is_finite())
}

fn rhythm(node: &Node) -> Value {
    let mut value = Value::default();
    for c in node.children() {
        match c.name {
            "NoteValue" => {
                let part = c
                    .plain()
                    .trim_end_matches(|c: char| c.is_ascii_alphabetic());
                value.part = match c.plain() {
                    "Long" | "DoubleWhole" | "Whole" => 1,
                    "Half" => 2,
                    "Quarter" => 4,
                    "Eighth" => 8,
                    _ => match part.parse::<u16>() {
                        Ok(part) if part.is_power_of_two() && part <= 256 => part,
                        _ => 4,
                    },
                };
                // Two and four whole notes, as a tuplet of one.
                value.tuplet = match c.plain() {
                    "Long" => (1, 4),
                    "DoubleWhole" => (1, 2),
                    _ => value.tuplet,
                };
            }
            "PrimaryTuplet" => {
                let of = |name| c.attribute(name).and_then(|n| n.parse::<u8>().ok());
                if let (Some(num @ 1..), Some(den @ 1..)) = (of("num"), of("den")) {
                    value.tuplet = (num, den);
                }
            }
            "AugmentationDot" => {
                let count = c.attribute("count").and_then(|n| n.parse().ok());
                value.dots = count.unwrap_or(1u8).min(2);
            }
            _ => {}
        }
    }
    value
}

/// A change somewhere in the song.
struct Automation {
    kind: String,
    bar: usize,
    position: f64,
    linear: bool,
    value: String,
}

fn automations(list: &Node) -> Vec<Automation> {
    let list = list.children().filter(|a| a.name == "Automation");
    list.take(MOST_CHANGES)
        .map(|a| Automation {
            kind: a.text_of("Type"),
            bar: number(a.child("Bar")).unwrap_or(0),
            position: finite(a.child("Position")).unwrap_or(0.0).clamp(0.0, 1e4),
            linear: a.text_of("Linear") == "true",
            value: a.text_of("Value"),
        })
        .collect()
}

impl Automation {
    /// Where in the bar, in quarters, for a position that is a part of the bar.
    fn at(&self, bar: &MasterBar) -> Frac {
        near(self.position * bar.length().to_f64())
    }

    fn number(&self) -> Option<f64> {
        let first = self.value.split_ascii_whitespace().next()?;
        first.parse().ok().filter(|n: &f64| n.is_finite())
    }
}

/// Quarters as the simplest fraction that they can be. (The file has six digits.)
fn near(quarters: f64) -> Frac {
    let off = |d: i64| (quarters - (quarters * d as f64).round() / d as f64).abs();
    let d = (1..960).find(|d| off(*d) < 1e-5).unwrap_or(960);
    Frac::new((quarters * d as f64).round() as i64, d)
}

impl<'a> Reader<'a> {
    fn lose(&mut self, what: &str) {
        self.score.lost.add(what, self.bar);
    }

    fn head(&mut self, node: &Node) {
        for c in node.children() {
            match c.name {
                "Title" => self.score.title = c.text(),
                "SubTitle" => self.score.subtitle = c.text(),
                "Artist" => self.score.artist = c.text(),
                "Album" => self.score.album = c.text(),
                "Copyright" => self.score.copyright = c.text(),
                _ => {}
            }
        }
    }

    fn master_bar(&mut self, node: &Node, i: usize) -> MasterBar {
        let mut bar = MasterBar {
            beats: 4,
            unit: 4,
            ..MasterBar::default()
        };
        for c in node.children() {
            match c.name {
                "Time" => {
                    if let Some((beats, unit)) = c.plain().split_once('/') {
                        let beats = beats.trim().parse().unwrap_or(4u16);
                        let unit = unit.trim().parse().unwrap_or(4u16);
                        bar.beats = beats.clamp(1, 64);
                        bar.unit = match unit {
                            1..=64 if unit.is_power_of_two() => unit,
                            _ => 4,
                        };
                    }
                }
                "FreeTime" => self.free.push(i),
                "Section" => {
                    let (letter, text) = (c.text_of("Letter"), c.text_of("Text"));
                    bar.section = match (letter.is_empty(), text.is_empty()) {
                        (false, false) => format!("{letter}: {text}"),
                        _ => letter + &text,
                    };
                }
                "Repeat" => {
                    bar.repeat_open = c.attribute("start") == Some("true");
                    if c.attribute("end") == Some("true") {
                        let times = c.attribute("count").and_then(|n| n.parse().ok());
                        bar.repeat_times = times.unwrap_or(2u8).max(2);
                    }
                }
                "AlternateEndings" => {
                    for n in c.words().filter_map(|n| n.parse::<u32>().ok()) {
                        if (1..=32).contains(&n) {
                            bar.endings |= 1 << (n - 1);
                        }
                    }
                }
                "TripletFeel" => {
                    let of = c.plain();
                    let pair = match of.ends_with("16th") {
                        true => Pair::Sixteenths,
                        false => Pair::Eighths,
                    };
                    bar.feel = match of {
                        t if t.starts_with("Triplet") => Feel::Triplet(pair),
                        t if t.starts_with("Dotted") => Feel::Dotted(pair),
                        t if t.starts_with("Scottish") => Feel::Scottish(pair),
                        _ => Feel::Straight,
                    };
                }
                "Directions" => bar.signs.extend(c.children().take(32).filter_map(sign)),
                "Fermatas" => self.score.lost.add("a fermata", i),
                _ => {}
            }
        }
        bar
    }

    fn tempos(&mut self, list: &[Automation]) {
        for a in list.iter().filter(|a| a.kind == "Tempo") {
            let Some(bar) = self.score.bars.get_mut(a.bar) else {
                continue;
            };
            let unit = a.value.split_ascii_whitespace().nth(1);
            // Beats a minute: of eighths, quarters, dotted quarters ...
            let quarters = match unit {
                Some("1") => 0.5,
                Some("3") => 1.5,
                Some("4") => 2.0,
                Some("5") => 3.0,
                _ => 1.0,
            };
            let Some(bpm) = a.number().filter(|n| *n > 0.0) else {
                continue;
            };
            let change = TempoChange {
                at: a.at(bar),
                bpm: (bpm * quarters).clamp(1.0, 1000.0),
                glides: a.linear,
            };
            bar.tempos.retain(|t| t.at != change.at);
            bar.tempos.push(change);
        }
        for bar in &mut self.score.bars {
            bar.tempos.sort_by_key(|t| t.at);
        }
        // What the song begins with is its tempo, and no change.
        let first = &mut self.score.bars[0].tempos;
        if let Some(start) = first.first().filter(|t| t.at.is_zero()).copied() {
            self.score.tempo = start.bpm;
            if !start.glides {
                first.remove(0);
            }
        }
    }

    /// The voices of a staff in a bar.
    fn staff(
        &mut self,
        id: &str,
        track: &Staves,
        staff: usize,
        voices: &mut Vec<Vec<Beat>>,
        most: &mut usize,
    ) -> Result<(), String> {
        let ids = self.bars.get(id).cloned().unwrap_or_default();
        for id in ids.iter().filter(|id| **id != "-1") {
            let beats = self.voices.get(id).cloned().unwrap_or_default();
            let mut voice = Vec::new();
            for id in beats.iter().filter(|id| **id != "-1") {
                let Some(beat) = self.beats.get(id).cloned() else {
                    continue;
                };
                let more = 1 + beat.notes.len();
                *most = most
                    .checked_sub(more)
                    .ok_or("the score has too many notes")?;
                voice.push(self.beat(&beat, track, staff));
            }
            *most = most.checked_sub(1).ok_or("the score has too many notes")?;
            if !voice.is_empty() {
                voices.push(voice);
            }
        }
        Ok(())
    }

    fn beat(&mut self, one: &OneBeat, track: &Staves, staff: usize) -> Beat {
        for what in &one.lost {
            self.lose(what);
        }
        let mut beat = Beat {
            value: self.rhythms.get(one.rhythm).copied().unwrap_or_default(),
            grace: one.grace,
            text: one.text.clone(),
            chord: track.chords.get(&one.chord).cloned().unwrap_or_default(),
            whammy: one.whammy.clone(),
            ..Beat::default()
        };
        for id in &one.notes {
            let Some(note) = self.notes.get(id).cloned() else {
                continue;
            };
            let note = self.note(&note, one, track, staff);
            beat.notes.extend(note);
        }
        if let Some((way, ticks)) = one.brush {
            strum(&mut beat.notes, way, ticks);
        }
        beat
    }

    fn note(&mut self, one: &OneNote, of: &OneBeat, track: &Staves, staff: usize) -> Option<Note> {
        for what in &one.lost {
            self.lose(what);
        }
        let mut note = Note {
            fret: one.fret,
            vel: shape::marked(shape::dynamic(of.dynamic), one.play.mark),
            tie: one.tie,
            play: one.play,
            leads: one.leads,
            ..Note::default()
        };
        if let Some(vel) = one.velocity {
            note.vel = vel.clamp(1, 127);
        }
        if of.play.strike != Strike::Pluck {
            note.play.strike = of.play.strike;
        }
        if note.play.vibrato == Shake::None {
            note.play.vibrato = of.play.vibrato;
        }
        note.play.stroke = of.play.stroke;
        note.play.tremolo = of.play.tremolo;
        if track.track.kind == Kind::Drums {
            let Some(key) = one.drum(&track.drums) else {
                self.lose("a drum that no key is known for");
                return None;
            };
            note.pitch = key;
            return Some(note);
        }
        let staff = &track.staves[staff];
        let strings = staff.tuning.len();
        // (0 is the thickest.)
        let string = one.string.and_then(|s| strings.checked_sub(s + 1));
        let stopped = match string {
            Some(string) => {
                note.play.string = string as u8 + 1;
                staff.tuning[string] as i32 + staff.capo as i32 + one.fret as i32
            }
            None => one.pitch? as i32,
        };
        note.pitch = stopped.clamp(0, 127) as u8;
        if track.track.kind != Kind::Strings {
            (note.play.string, note.fret) = (0, 0);
        }
        if let Some((kind, touched)) = one.harmonic {
            let mut key = note.pitch;
            if kind == Harmonic::Natural {
                key = note.pitch.saturating_sub(one.fret);
            }
            match shape::harmonic(&mut note.play, kind, key, touched) {
                Some(pitch) => {
                    note.pitch = pitch;
                    if kind == Harmonic::Natural {
                        note.fret = 0;
                    }
                }
                None => self.lose("a harmonic where the string has none"),
            }
        }
        if let Some((key, ticks)) = one.trill {
            let to = key - stopped;
            if (-12..=12).contains(&to) && to != 0 {
                (note.play.trill, note.play.trill_ticks) = (to as i8, ticks);
            }
        }
        Some(note)
    }
}

/// `<Target>Coda</Target>`, `<Jump>DaSegnoAlFine</Jump>`.
fn sign(node: Node) -> Option<Sign> {
    let name = node.plain();
    if node.name == "Target" {
        return Some(match name {
            "Coda" => Sign::Coda,
            "DoubleCoda" => Sign::DoubleCoda,
            "Segno" => Sign::Segno,
            "SegnoSegno" => Sign::SegnoSegno,
            "Fine" => Sign::Fine,
            _ => return None,
        });
    }
    match name {
        "DaCoda" => return Some(Sign::DaCoda),
        "DaDoubleCoda" => return Some(Sign::DaDoubleCoda),
        _ => {}
    }
    let (to, until) = name.split_once("Al").unwrap_or((name, ""));
    let to = match to {
        "DaCapo" => Target::Start,
        "DaSegno" => Target::Segno,
        "DaSegnoSegno" => Target::SegnoSegno,
        _ => return None,
    };
    let until = match until {
        "Coda" => Until::Coda,
        "DoubleCoda" => Until::DoubleCoda,
        "Fine" => Until::Fine,
        _ => Until::End,
    };
    Some(Sign::Back { to, until })
}

/// A track with what its notes are read by.
struct Staves {
    track: Track,
    staves: Vec<Staff>,
    /// The key of each drum its notes name.
    drums: Vec<u8>,
    /// By id.
    chords: HashMap<String, String>,
    /// Volume, place and sound: the bar, quarters in it or a part of it, and what.
    changes: Vec<(Automation, Change)>,
}

#[derive(Clone, Default)]
struct Staff {
    /// The thinnest first.
    tuning: Vec<u8>,
    capo: u8,
    frets: u8,
}

impl Staves {
    fn read(node: &Node, score: &mut Score) -> Staves {
        let mut track = Track {
            volume: 0.8,
            ..Track::default()
        };
        // What an instrument is, where nothing else says it.
        let mut instrument = String::new();
        let mut of_all = Staff::default();
        let mut staves: Vec<Staff> = Vec::new();
        let mut drums = Vec::new();
        let mut chords = HashMap::new();
        let mut sounds: Vec<(String, u8)> = Vec::new();
        let mut changes: Vec<(Automation, Change)> = Vec::new();
        let mut switches = Vec::new();
        for c in node.children() {
            match c.name {
                "Name" => track.name = c.text(),
                "Instrument" => {
                    instrument = c.attribute("ref").unwrap_or("").to_ascii_lowercase();
                }
                "InstrumentSet" => {
                    instrument = c.text_of("Type").to_ascii_lowercase();
                    drums = articulations(&c);
                }
                "GeneralMidi" | "MidiConnection" | "MIDISettings" => {
                    if c.attribute("table") == Some("Percussion") {
                        track.kind = Kind::Drums;
                    }
                    if let Some(program) = number::<u8>(c.child("Program")) {
                        track.program = program.min(127);
                    }
                    track.port = number(c.child("Port")).unwrap_or(0u8).min(3);
                    track.channel = number(c.child("PrimaryChannel")).unwrap_or(0u8).min(15);
                }
                "Sounds" => {
                    for s in c.children().filter(|s| s.name == "Sound").take(256) {
                        let midi = s.child("MIDI");
                        let program = midi.and_then(|m| number::<u8>(m.child("Program")));
                        let bank = midi.and_then(|m| number::<u8>(m.child("MSB")));
                        let program = program.unwrap_or(0).min(127);
                        if sounds.is_empty() {
                            track.program = program;
                            track.bank = bank.unwrap_or(0).min(127);
                        }
                        let name = ["Path", "Name", "Role"].map(|n| s.text_of(n)).join(";");
                        sounds.push((name, program));
                    }
                }
                "PlaybackState" => {
                    track.solo = c.plain() == "Solo";
                    track.mute = c.plain() == "Mute";
                }
                "Properties" => of_all.read(&c, &mut chords, score),
                "Staves" => {
                    for s in c.children().filter(|s| s.name == "Staff").take(8) {
                        let mut staff = Staff::default();
                        if let Some(list) = s.child("Properties") {
                            staff.read(&list, &mut chords, score);
                        }
                        staves.push(staff);
                    }
                }
                "RSE" => mixer(&c, &mut track, &mut changes, score),
                "Automations" => switches = automations(&c),
                "Lyrics" if !c.plain().is_empty() && c.children().any(|l| has_words(&l)) => {
                    score.lost.add("lyrics", 0);
                }
                _ => {}
            }
        }
        for a in switches {
            match a.kind.as_str() {
                "Sound" => {
                    let sound = sounds.iter().find(|s| s.0 == a.value);
                    let Some(program) = sound.map(|s| s.1) else {
                        continue;
                    };
                    if a.bar == 0 && a.position <= 0.0 {
                        track.program = program;
                    } else {
                        changes.push((a, Change::Program(program)));
                    }
                }
                "SustainPedal" => score.lost.add("the sustain pedal", a.bar),
                _ => {}
            }
        }
        if instrument == "drumkit" || instrument.starts_with("drmkt") || track.channel == 9 {
            track.kind = Kind::Drums;
        }
        // Two staves are a piano's, whatever it is called.
        let grand = instrument.ends_with("-gs") || instrument.ends_with("grandstaff");
        if staves.is_empty() {
            staves.push(of_all);
            if grand {
                staves.push(staves[0].clone());
            }
        }
        const FRETTED: [&str; 14] = [
            "guitar",
            "gtr",
            "bass",
            "banjo",
            "bjo",
            "ukulele",
            "ukulélé",
            "uku",
            "mandolin",
            "mnd",
            "lute",
            "sitar",
            "bouzouki",
            "dobro",
        ];
        let first = &staves[0];
        let not = ["contrabass", "double", "flute", "bassoon"];
        let has = |names: &[&str]| names.iter().any(|name| instrument.contains(name));
        let fretted = has(&FRETTED) && !has(&not);
        if track.kind != Kind::Drums {
            track.kind = match fretted && staves.len() == 1 && !first.tuning.is_empty() {
                true => Kind::Strings,
                false => Kind::Other,
            };
        }
        track.tuning = first.tuning.clone();
        (track.capo, track.frets) = (first.capo, first.frets);
        if track.frets == 0 && !track.tuning.is_empty() {
            // (Version 6 does not say how many.)
            track.frets = 24;
        }
        Staves {
            track,
            staves,
            drums,
            chords,
            changes,
        }
    }
}

fn has_words(line: &Node) -> bool {
    !line.text_of("Text").is_empty()
}

impl Staff {
    fn read(&mut self, list: &Node, chords: &mut HashMap<String, String>, score: &mut Score) {
        for p in list.children().filter(|p| p.name == "Property") {
            match p.attribute("name").unwrap_or("") {
                "Tuning" => {
                    let keys = p.child("Pitches").map(|p| p.words().take(12));
                    let keys = keys.into_iter().flatten().map(|k| k.parse().unwrap_or(0u8));
                    self.tuning = keys.map(|k| k.min(115)).collect();
                    // (The thickest is the first in the file.)
                    self.tuning.reverse();
                }
                "CapoFret" => self.capo = number(p.child("Fret")).unwrap_or(0u8).min(24),
                "FretCount" => self.frets = number(p.child("Number")).unwrap_or(0u8).min(36),
                "PartialCapoFret" => {
                    if number::<i32>(p.child("Fret")).unwrap_or(0) > 0 {
                        score.lost.add("a capo over some of the strings", 0);
                    }
                }
                "DiagramCollection" | "ChordCollection" => {
                    let Some(items) = p.child("Items") else {
                        continue;
                    };
                    for item in items.children() {
                        let of = |name| item.attribute(name).unwrap_or("").to_owned();
                        chords.insert(of("id"), of("name"));
                    }
                }
                _ => {}
            }
        }
    }
}

/// The keys of a drum kit's articulations, in the order that notes name them by.
fn articulations(set: &Node) -> Vec<u8> {
    let elements = set.child("Elements");
    let elements = elements.iter().flat_map(|e| e.children());
    let lists = elements.filter_map(|e| e.child("Articulations"));
    let each = lists.flat_map(|l| l.children().filter(|a| a.name == "Articulation"));
    each.map(|a| number::<u8>(a.child("OutputMidiNumber")).unwrap_or(0))
        .take(1024)
        .collect()
}

/// The volume and place of a track in the mixer.
fn mixer(
    node: &Node,
    track: &mut Track,
    changes: &mut Vec<(Automation, Change)>,
    score: &mut Score,
) {
    let Some(strip) = node.child("ChannelStrip") else {
        return;
    };
    if let Some(list) = strip.child("Parameters") {
        let values: Vec<f32> = list
            .words()
            .take(16)
            .map(|v| v.parse().unwrap_or(0.5))
            .collect();
        // The eleventh and twelfth.
        if let Some([pan, volume]) = values.get(11..13) {
            track.volume = volume.clamp(0.0, 1.0);
            track.pan = (2.0 * pan - 1.0).clamp(-1.0, 1.0);
        }
    }
    let Some(list) = strip.child("Automations") else {
        return;
    };
    let list = automations(&list);
    for kind in ["DSPParam_11", "DSPParam_12"] {
        let count = list.iter().filter(|a| a.kind == kind).count();
        if count < 2 {
            // (One alone says what the mixer says.)
            continue;
        }
        if list.iter().any(|a| a.kind == kind && a.linear) {
            score.lost.add("a volume or place that glides: it jumps", 0);
        }
    }
    let of = |kind: &str| list.iter().filter(|a| a.kind == kind).count() > 1;
    let (pans, volumes) = (of("DSPParam_11"), of("DSPParam_12"));
    for a in list {
        let Some(value) = a.number().map(|v| (v as f32).clamp(0.0, 1.0)) else {
            continue;
        };
        let first = a.bar == 0 && a.position <= 0.0;
        match a.kind.as_str() {
            "DSPParam_11" if pans && first => track.pan = 2.0 * value - 1.0,
            "DSPParam_12" if volumes && first => track.volume = value,
            "DSPParam_11" if pans => changes.push((a, Change::Pan(2.0 * value - 1.0))),
            "DSPParam_12" if volumes => changes.push((a, Change::Volume(value))),
            _ => {}
        }
    }
}

/// Gives the changes of a track to its beats: each to the first that is not before it.
fn settle(track: &mut Track, changes: &[(Automation, Change)], score: &Score) {
    for (a, change) in changes {
        let Some(bar) = score.bars.get(a.bar) else {
            continue;
        };
        // (A sound's place is in quarters, the others' is a part of the bar.)
        let mut at = match change {
            Change::Program(_) => near(a.position),
            _ => a.at(bar),
        };
        for voices in track.bars.iter_mut().skip(a.bar) {
            let mut first: Option<(Frac, &mut Beat)> = None;
            for voice in voices {
                let mut place = Frac::ZERO;
                for beat in voice {
                    if beat.grace != Grace::None {
                        continue;
                    }
                    let here = place;
                    place = place + beat.value.length();
                    // (A little before it is at it.)
                    if here + Frac::new(1, 500) >= at {
                        if first.as_ref().is_none_or(|f| here < f.0) {
                            first = Some((here, beat));
                        }
                        break;
                    }
                }
            }
            if let Some((_, beat)) = first {
                beat.changes.push(*change);
                break;
            }
            at = Frac::ZERO;
        }
    }
}

/// Puts each change of the tempo on the beat it is written over: six digits do not say exactly
/// where in a bar of tuplets that is.
fn on_beats(score: &mut Score) {
    let (bars, tracks) = (&mut score.bars, &score.tracks);
    for (i, bar) in bars
        .iter_mut()
        .enumerate()
        .filter(|b| !b.1.tempos.is_empty())
    {
        let mut places = Vec::new();
        for voice in tracks.iter().filter_map(|t| t.bars.get(i)).flatten() {
            let mut at = Frac::ZERO;
            for beat in voice.iter().filter(|b| b.grace == Grace::None) {
                places.push(at);
                at = at + beat.value.length();
            }
        }
        places.sort_unstable();
        places.dedup();
        for tempo in &mut bar.tempos {
            let off = |p: &Frac| (p.to_f64() - tempo.at.to_f64()).abs();
            let next = places.partition_point(|p| *p < tempo.at);
            let around = &places[next.saturating_sub(1)..(next + 1).min(places.len())];
            let nearest = around.iter().min_by(|a, b| off(a).total_cmp(&off(b)));
            if let Some(place) = nearest.filter(|p| off(p) < 2e-5) {
                tempo.at = *place;
            }
        }
        bar.tempos.dedup_by_key(|t| t.at);
    }
}

/// A beat as the file has it, once.
#[derive(Clone, Default)]
struct OneBeat<'a> {
    rhythm: &'a str,
    notes: Vec<&'a str>,
    grace: Grace,
    /// From 1 for `ppp` to 8 for `fff`.
    dynamic: i32,
    text: String,
    chord: String,
    whammy: Vec<(f32, f32)>,
    /// The ticks a stroke takes over all strings.
    brush: Option<(Stroke, u32)>,
    play: Play,
    lost: Vec<&'static str>,
}

/// A curve in four points, as bends and the whammy bar have it: places in hundredths, values in
/// hundredths of a whole tone.
#[derive(Clone, Copy, Default)]
struct Curve {
    origin: (Option<f64>, Option<f64>),
    middle: Option<f64>,
    middles: (Option<f64>, Option<f64>),
    end: (Option<f64>, Option<f64>),
}

impl Curve {
    /// Takes `OriginValue`, `MiddleOffset1` and so on.
    fn set(&mut self, name: &str, value: Option<f64>) {
        match name {
            "OriginOffset" => self.origin.0 = value,
            "OriginValue" => self.origin.1 = value,
            "MiddleValue" => self.middle = value,
            "MiddleOffset1" => self.middles.0 = value,
            "MiddleOffset2" => self.middles.1 = value,
            "DestinationOffset" => self.end.0 = value,
            "DestinationValue" => self.end.1 = value,
            _ => {}
        }
    }

    fn points(&self) -> Vec<(f32, f32)> {
        let point = |at: f64, value: f64| (at as f32 / 100.0, 2.0 * value as f32);
        let value = |v: Option<f64>| v.unwrap_or(0.0);
        let mut out = vec![point(value(self.origin.0), value(self.origin.1))];
        if let Some(middle) = self.middle {
            match self.middles {
                (None, None) => out.push(point(50.0, middle)),
                (a, b) => out.extend([a, b].into_iter().flatten().map(|at| point(at, middle))),
            }
        }
        out.push(point(self.end.0.unwrap_or(100.0), value(self.end.1)));
        // (Both in the middle may be at one place.)
        out.dedup();
        out
    }
}

impl<'a> OneBeat<'a> {
    fn read(node: &Node<'a>) -> OneBeat<'a> {
        let mut beat = OneBeat {
            dynamic: 6,
            ..OneBeat::default()
        };
        // How long a stroke takes from string to string, in ticks of 480 a quarter.
        let mut long = None;
        for c in node.children() {
            match c.name {
                "Rhythm" => beat.rhythm = c.attribute("ref").unwrap_or(""),
                "Notes" => beat.notes = c.words().filter(|id| *id != "-1").take(64).collect(),
                "Dynamic" => {
                    let names = ["PPP", "PP", "P", "MP", "MF", "F", "FF", "FFF"];
                    let at = names.iter().position(|n| *n == c.plain());
                    beat.dynamic = at.map_or(6, |i| i as i32 + 1);
                }
                "GraceNotes" => {
                    beat.grace = match c.plain() {
                        "OnBeat" => Grace::OnBeat,
                        _ => Grace::Before,
                    }
                }
                "Tremolo" => {
                    beat.play.tremolo = match c.plain() {
                        "1/2" => 480,
                        "1/4" => 240,
                        _ => 120,
                    }
                }
                "Chord" => beat.chord = c.text(),
                "FreeText" => beat.text = c.text(),
                "Arpeggio" => {
                    let way = match c.plain() {
                        "Up" => Stroke::Up,
                        _ => Stroke::Down,
                    };
                    beat.brush = Some((way, 480));
                }
                "Whammy" => {
                    let mut curve = Curve::default();
                    for name in ["origin", "middle", "destination"] {
                        for of in ["Value", "Offset", "Offset1", "Offset2"] {
                            let value = c.attribute(&format!("{name}{of}"));
                            let value = value.and_then(|v| v.parse::<f64>().ok());
                            let name = name[..1].to_ascii_uppercase() + &name[1..] + of;
                            curve.set(&name, value.filter(|v| v.is_finite()));
                        }
                    }
                    beat.whammy = curve.points();
                }
                "Properties" => beat.properties(&c),
                "XProperties" => long = extra(&c, "687935489"),
                "Fadding" => beat.lost.push("a fade in, a fade out or a swell"),
                "Hairpin" => beat.lost.push("a crescendo or decrescendo"),
                "Wah" => beat.lost.push("wah-wah"),
                "Golpe" => beat.lost.push("a golpe"),
                "DeadSlapped" => beat.lost.push("a slap on dead strings"),
                _ => {}
            }
        }
        if let (Some((_, ticks)), Some(long)) = (&mut beat.brush, long) {
            *ticks = 2 * long.clamp(0, 480) as u32;
        }
        beat
    }

    fn properties(&mut self, node: &Node) {
        let (mut curve, mut bar) = (Curve::default(), false);
        for p in node.children() {
            let name = p.attribute("name").unwrap_or("");
            let up = || p.child("Direction").is_some_and(|d| d.plain() == "Up");
            let way = |up| if up { Stroke::Up } else { Stroke::Down };
            match name {
                "Brush" => self.brush = Some((way(up()), 120)),
                "PickStroke" => self.play.stroke = way(up()),
                "Slapped" => self.play.strike = Strike::Slap,
                "Popped" => self.play.strike = Strike::Pop,
                "VibratoWTremBar" => {
                    let wide = p.child("Strength").is_some_and(|s| s.plain() == "Wide");
                    self.play.vibrato = if wide { Shake::Wide } else { Shake::Slight };
                }
                "WhammyBar" => bar = true,
                "Rasgueado" => self.lost.push("rasgueado"),
                _ => {
                    if let Some(name) = name.strip_prefix("WhammyBar") {
                        curve.set(name, finite(p.child("Float")));
                    }
                }
            }
        }
        if bar {
            self.whammy = curve.points();
        }
    }
}

/// A number among those that have an id for a name.
fn extra(node: &Node, id: &str) -> Option<i32> {
    let mut all = node.children();
    number(all.find(|c| c.attribute("id") == Some(id))?.child("Int"))
}

/// A note as the file has it, once.
#[derive(Clone, Default)]
struct OneNote {
    /// From the thickest.
    string: Option<usize>,
    fret: u8,
    /// Where it says the key itself.
    pitch: Option<u8>,
    drum: Option<usize>,
    /// (Of Guitar Pro 6.)
    element: Option<(usize, usize)>,
    velocity: Option<u8>,
    tie: bool,
    leads: Reach,
    play: Play,
    /// Which, and how many frets over the stopped one it is touched.
    harmonic: Option<(Harmonic, f64)>,
    /// The other key, and the ticks of each.
    trill: Option<(i32, u16)>,
    lost: Vec<&'static str>,
}

impl OneNote {
    fn read(node: &Node) -> OneNote {
        let mut note = OneNote::default();
        for c in node.children() {
            match c.name {
                "Properties" => note.properties(&c),
                "Velocity" => note.velocity = number(Some(c)),
                "AntiAccent" if c.plain().eq_ignore_ascii_case("normal") => {
                    note.play.mark = Mark::Ghost;
                }
                "Accent" => {
                    let bits: u32 = number(Some(c)).unwrap_or(0);
                    note.play.staccato = bits & 0x03 != 0;
                    if bits & 0x04 != 0 {
                        note.play.mark = Mark::Heavy;
                    } else if bits & 0x08 != 0 {
                        note.play.mark = Mark::Accent;
                    }
                }
                "LetRing" => note.play.ring = true,
                "Trill" => {
                    let ticks = node.child("XProperties");
                    let ticks = ticks.and_then(|x| extra(&x, "688062467")).unwrap_or(120);
                    let key = number(Some(c));
                    note.trill =
                        key.map(|k: i32| (k.clamp(-999, 999), 2 * ticks.clamp(15, 480) as u16));
                }
                "Tie" => note.tie = c.attribute("destination") == Some("true"),
                "Vibrato" => {
                    note.play.vibrato = match c.plain() {
                        "Wide" => Shake::Wide,
                        _ => Shake::Slight,
                    }
                }
                "InstrumentArticulation" => note.drum = number(Some(c)),
                "Ornament" => note.lost.push("a turn or a mordent"),
                "Duration" => note.lost.push("a note's own length in percent"),
                _ => {}
            }
        }
        note
    }

    fn properties(&mut self, node: &Node) {
        let (mut curve, mut bent) = (Curve::default(), false);
        let (mut kind, mut touched) = (None, 12.0);
        let (mut octave, mut tone) = (None, None);
        for p in node.children() {
            let name = p.attribute("name").unwrap_or("");
            match name {
                "String" => self.string = number(p.child("String")),
                "Fret" => self.fret = number(p.child("Fret")).unwrap_or(0u8).min(99),
                "Midi" => self.pitch = number(p.child("Number")).filter(|n: &u8| *n < 128),
                "Octave" => octave = number::<i32>(p.child("Number")),
                "Tone" => tone = number::<i32>(p.child("Step")),
                "Element" => {
                    let of = self.element.map_or(0, |e| e.1);
                    self.element = number(p.child("Element")).map(|e| (e, of));
                }
                "Variation" => {
                    let of = number(p.child("Variation")).unwrap_or(0);
                    self.element = self.element.map(|e| (e.0, of));
                }
                "Tapped" | "LeftHandTapped" => self.play.strike = Strike::Tap,
                "HarmonicType" => {
                    let name = p.child("HType").map_or("", |t| t.plain());
                    kind = match name.to_ascii_lowercase().as_str() {
                        "natural" => Some(Harmonic::Natural),
                        "artificial" => Some(Harmonic::Artificial),
                        "pinch" => Some(Harmonic::Pinch),
                        "tap" => Some(Harmonic::Tapped),
                        "semi" => {
                            self.lost.push("a semi harmonic: it is a pinch harmonic");
                            Some(Harmonic::Pinch)
                        }
                        "feedback" => {
                            self.lost.push("feedback: it is a pinch harmonic");
                            Some(Harmonic::Pinch)
                        }
                        _ => None,
                    }
                }
                "HarmonicFret" => touched = finite(p.child("HFret")).unwrap_or(12.0),
                "Muted" => self.play.damp = Damp::Dead,
                "PalmMuted" if self.play.damp != Damp::Dead => self.play.damp = Damp::Palm,
                "Bended" => bent = true,
                "HopoOrigin" => self.leads = Reach::Hammer,
                "Slide" => self.slide(number(p.child("Flags")).unwrap_or(0)),
                _ => {
                    if let Some(name) = name.strip_prefix("Bend") {
                        curve.set(name, finite(p.child("Float")));
                    }
                }
            }
        }
        if bent {
            self.play.bend = shape::bend(&curve.points());
        }
        self.harmonic = kind.map(|k| (k, touched));
        if let (Some(octave), None) = (octave, self.pitch) {
            let key = octave.clamp(-9, 99) * 12 + tone.unwrap_or(0).clamp(0, 11);
            self.pitch = u8::try_from(key).ok().filter(|k| *k < 128);
        }
    }

    fn slide(&mut self, bits: u32) {
        match bits {
            b if b & 1 != 0 => self.leads = Reach::Shift,
            b if b & 2 != 0 => self.leads = Reach::Slide,
            b if b & 4 != 0 => self.play.slide_out = SlideOut::Down,
            b if b & 8 != 0 => self.play.slide_out = SlideOut::Up,
            _ => {}
        }
        match bits {
            b if b & 16 != 0 => self.play.slide_in = SlideIn::Below,
            b if b & 32 != 0 => self.play.slide_in = SlideIn::Above,
            _ => {}
        }
        if bits & 0xC0 != 0 {
            self.lost.push("a pick slide");
        }
    }

    /// The key of General MIDI that a note of a drum kit plays.
    fn drum(&self, kit: &[u8]) -> Option<u8> {
        let known = |key: &u8| (27..=87).contains(key);
        if let Some((element, variation)) = self.element {
            return six(element, variation);
        }
        if let Some(i) = self.drum {
            // (Where the kit has not so many, the number is the key.)
            let key = kit.get(i).copied().filter(known);
            if let Some(key) = key.or(u8::try_from(i).ok().filter(known)) {
                return Some(key);
            }
        }
        self.pitch.filter(known).or(Some(self.fret).filter(known))
    }
}

/// The key of a drum by its element and variation, that Guitar Pro 6 has numbers for.
fn six(element: usize, variation: usize) -> Option<u8> {
    const KEYS: [[u8; 3]; 17] = [
        [36; 3],
        // The snare: hit, on the rim, a stick on the side.
        [38, 38, 37],
        // Three cowbells.
        [56; 3],
        [56; 3],
        [56; 3],
        // Five toms.
        [43; 3],
        [45; 3],
        [47; 3],
        [48; 3],
        [50; 3],
        // The hihat: closed, half, open; and with the foot.
        [42, 46, 46],
        [44; 3],
        // Two crashes, a splash.
        [57; 3],
        [49; 3],
        [55; 3],
        // The ride: its middle, its edge, its bell.
        [51, 51, 53],
        [52; 3],
    ];
    KEYS.get(element).map(|k| k[variation.min(2)])
}
