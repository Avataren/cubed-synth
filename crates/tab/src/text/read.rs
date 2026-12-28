//! Reads the exact form: see `FORMAT.md`. It takes what people and language models write by
//! hand, and says of every mistake which bar and which line it is on.

use cubed_tracker::native::tab::{
    overtone, Bend, BendKind, Damp, Fretboard, Harmonic, Play, Reach, Stroke, MAX_LATE, MAX_STRINGS,
};

use super::marks::Marks;
use super::pitch;
use super::value::{self, Length};
use super::{Mistake, OpenTie, Reading, TextError};
use crate::frac::Frac;
use crate::harmonic;
use crate::stretch::{Bar, Frame, TabNote, VELOCITY};

/// The longest text.
const MOST_TEXT: usize = 8 << 20;
const MOST_BARS: usize = 4096;
const MOST_NOTES: usize = 262_144;
/// (4096 patterns of 256 rows.)
const MOST_TICKS: u32 = 4096 * 256 * 240;
/// The letters of a title.
const MOST_NAME: usize = 200;
/// Mistakes that are told at once.
const MOST_MISTAKES: usize = 12;

/// Where a note is on its string.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Place {
    Fret(u8),
    /// The open string, damped.
    Dead,
    /// A natural harmonic of the open string.
    Touched(f64),
    /// The key that sounds, whatever the fret.
    Key(u8),
}

#[derive(Clone, Debug)]
struct Written {
    /// 0: not chosen.
    string: u8,
    place: Place,
    marks: Marks,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Time {
    Of(Length),
    /// It takes its time from the beat before.
    Grace,
    /// To the end of the bar.
    Rest,
}

#[derive(Clone, Debug)]
struct Beat {
    line: usize,
    time: Time,
    marks: Marks,
    notes: Vec<Written>,
    /// It has its `r`.
    rested: bool,
}

#[derive(Clone, Debug, Default)]
struct Measure {
    number: Option<u32>,
    meter: Option<(u16, u16)>,
    line: usize,
    beats: Vec<Beat>,
    /// The bar it is the same as.
    like: Option<u32>,
}

impl Beat {
    fn is_timed(&self) -> bool {
        matches!(self.time, Time::Of(_))
    }
}

struct Reader<'a> {
    frame: &'a Frame,
    fretboard: Fretboard,
    velocity: u8,
    meter: Option<(u16, u16)>,
    bars: Vec<Measure>,
    /// A bar has begun, or its line has ended with one.
    open: bool,
    mistakes: Vec<Mistake>,
    warnings: Vec<String>,
    tempo: Option<f64>,
    title: String,
    artist: String,
}

pub(super) fn read(text: &str, frame: &Frame) -> Result<Reading, TextError> {
    let mut r = Reader {
        frame,
        fretboard: frame.fretboard.clone(),
        velocity: VELOCITY,
        meter: None,
        bars: Vec::new(),
        open: false,
        mistakes: Vec::new(),
        warnings: Vec::new(),
        tempo: None,
        title: String::new(),
        artist: String::new(),
    };
    if text.len() > MOST_TEXT {
        return Err(TextError::one("the text is too long for a tab"));
    }
    for (i, line) in text.lines().enumerate() {
        if !r.of_song(i + 1, line.trim()) {
            r.line(i + 1, without_comment(line).trim());
        }
        if r.mistakes.len() >= MOST_MISTAKES {
            break;
        }
    }
    let reading = r.place();
    if r.mistakes.is_empty() {
        return Ok(reading);
    }
    r.mistakes.truncate(MOST_MISTAKES);
    Err(TextError {
        mistakes: r.mistakes,
    })
}

/// (`F#2` is a key: a comment has a space before it, or the line to itself.)
fn without_comment(line: &str) -> &str {
    let mut before = ' ';
    for (i, c) in line.char_indices() {
        if c == '#' && before.is_whitespace() {
            return &line[..i];
        }
        before = c;
    }
    line
}

/// The words of a line: what stands in brackets belongs to the word before.
fn words(line: &str) -> Result<Vec<String>, String> {
    let mut out: Vec<String> = Vec::new();
    let (mut depth, mut apart) = (0, true);
    for c in line.chars() {
        match c {
            '(' if depth == 0 => {
                depth = 1;
                if out.is_empty() {
                    out.push(String::new());
                }
                if let Some(last) = out.last_mut() {
                    // `6:0(palm) (vibrato)` is one list.
                    if last.ends_with(')') {
                        last.pop();
                        last.push(' ');
                    } else {
                        last.push('(');
                    }
                }
                apart = false;
            }
            '(' => return Err("a bracket in a bracket".to_owned()),
            ')' if depth == 0 => return Err("a ) without its (".to_owned()),
            ')' => {
                depth = 0;
                if let Some(last) = out.last_mut() {
                    last.push(')');
                }
                apart = true;
            }
            _ if depth > 0 => {
                if let Some(last) = out.last_mut() {
                    last.push(c);
                }
            }
            '|' => {
                if !out.last().is_some_and(|w| w == "|") {
                    out.push("|".to_owned());
                }
                apart = true;
            }
            // (Notes of a chord in square brackets are read as if they had none.)
            c if c.is_whitespace() || matches!(c, ',' | ';' | '[' | ']') => apart = true,
            c => {
                match out.last_mut().filter(|_| !apart) {
                    Some(last) => last.push(c),
                    None => out.push(c.to_string()),
                }
                apart = false;
            }
        }
    }
    if depth > 0 {
        return Err("a ( without its ) on the same line".to_owned());
    }
    Ok(out)
}

/// `6:0(palm)` as `6:0` and `palm`.
fn apart(word: &str) -> (&str, &str) {
    match word.split_once('(') {
        Some((head, marks)) => (head, marks.trim_end_matches(')')),
        None => (word, ""),
    }
}

fn is_word(text: &str, word: &str) -> bool {
    text.eq_ignore_ascii_case(word)
}

fn meter(text: &str) -> Option<(u16, u16)> {
    let (beats, unit) = text.split_once('/')?;
    let (beats, unit) = (beats.parse().ok()?, unit.parse().ok()?);
    ((1..=256).contains(&beats) && (1..=192).contains(&unit)).then_some((beats, unit))
}

/// `3`, or `3-6`.
fn range(text: &str) -> Option<(u32, u32)> {
    let (a, b) = text.split_once('-').unwrap_or((text, text));
    let (a, b): (u32, u32) = (a.trim().parse().ok()?, b.trim().parse().ok()?);
    (a <= b && b < 1 << 20).then_some((a, b))
}

impl Reader<'_> {
    fn wrong(&mut self, line: usize, text: impl Into<String>) {
        let bar = self.bars.last().and_then(|b| b.number);
        let text = text.into();
        self.mistakes.push(Mistake { bar, line, text });
    }

    /// What a line says of the whole song: `title`, `artist`, `tempo`. (A name may have a `#`.)
    fn of_song(&mut self, at: usize, line: &str) -> bool {
        let first = line.split([' ', '\t', '=', ':']).next().unwrap_or("");
        let rest = line[first.len()..].trim_start_matches([' ', '\t', '=', ':']);
        if is_word(first, "title") {
            self.title = rest.trim().chars().take(MOST_NAME).collect();
        } else if is_word(first, "artist") {
            self.artist = rest.trim().chars().take(MOST_NAME).collect();
        } else if is_word(first, "tempo") {
            let bpm = without_comment(rest).trim().trim_end_matches("bpm").trim();
            let bpm = bpm.parse::<f64>().ok();
            self.tempo = bpm.filter(|b| (10.0..=1000.0).contains(b));
            if self.tempo.is_none() {
                self.wrong(at, "tempo is a number, 10 to 1000 quarters a minute");
            }
        } else {
            return false;
        }
        true
    }

    fn line(&mut self, at: usize, line: &str) {
        if line.is_empty() || line.starts_with("```") {
            return;
        }
        let first = line.split([' ', '\t', '=', ':']).next().unwrap_or("");
        if is_word(first, "bar") || is_word(first, "bars") {
            let head = line[first.len()..].trim_start();
            return self.bar(at, head);
        }
        let rest = line[first.len()..].trim_start_matches([' ', '\t', '=', ':']);
        let header = ["strings", "tuning", "capo", "frets", "velocity", "meter"];
        if let Some(what) = header.iter().find(|h| is_word(first, h)) {
            if !self.bars.is_empty() {
                return self.wrong(at, format!("{what} stands before the first bar"));
            }
            if let Err(e) = self.header(what, rest) {
                self.wrong(at, e);
            }
            return;
        }
        self.beats(at, line);
    }

    fn header(&mut self, what: &str, rest: &str) -> Result<(), String> {
        let number = |least: u8, most: u8| {
            let n = rest.trim().parse::<u8>().ok();
            n.filter(|n| (least..=most).contains(n))
                .ok_or_else(|| format!("{what} is a number, {least} to {most}"))
        };
        match what {
            "velocity" => self.velocity = number(1, 127)?,
            "capo" => {
                let capo = number(0, 24)?;
                self.fretboard = Fretboard::new(
                    self.fretboard.tuning.clone(),
                    capo,
                    self.fretboard.frets.max(capo + 1),
                )?;
            }
            "frets" => {
                let frets = number(1, 36)?;
                let old = &self.fretboard;
                self.fretboard = Fretboard::new(old.tuning.clone(), old.capo, frets)?;
            }
            "meter" => {
                self.meter = Some(meter(rest.trim()).ok_or("meter is as 4/4 or 7/8")?);
            }
            _ => {
                let tuning = pitch::tuning(rest)?;
                let old = &self.fretboard;
                self.fretboard = Fretboard::new(tuning, old.capo, old.frets)?;
            }
        }
        Ok(())
    }

    /// `3 4/4: ...`, `5-8: r`, `7: = bar 3`.
    fn bar(&mut self, at: usize, text: &str) {
        let (head, rest) = match text.split_once(':') {
            // (Without its colon, `bar 3 e 6:0`: the head is what is a number or a metre.)
            Some((head, rest)) if head.split_whitespace().count() <= 2 => (head, rest),
            _ => {
                let mut end = 0;
                for word in text.split_inclusive([' ', '\t']).take(2) {
                    if range(word.trim()).is_none() && meter(word.trim()).is_none() {
                        break;
                    }
                    end += word.len();
                }
                text.split_at(end)
            }
        };
        let mut head = head.split_whitespace();
        let numbers = head.next().and_then(range);
        let own = head.next();
        let own_meter = own.and_then(meter);
        let Some((first, last)) = numbers.filter(|_| own.is_some() == own_meter.is_some()) else {
            self.bars.push(Measure {
                line: at,
                ..Measure::default()
            });
            self.open = true;
            return self.wrong(at, "a bar begins as 'bar 3:' or 'bar 3 6/8:'");
        };
        if (last - first) as usize + self.bars.len() >= MOST_BARS {
            return self.wrong(at, format!("a tab has at most {MOST_BARS} bars"));
        }
        let number = self.bars.last().and_then(|b| b.number);
        if number.is_some_and(|n| first <= n) {
            return self.wrong(at, format!("bar {first} is there already or out of order"));
        }
        let rest = rest.trim();
        let like = ["= bars", "= bar", "same as bars", "same as bar", "="]
            .iter()
            .find_map(|start| {
                let has = rest.get(..start.len())?;
                is_word(has, start).then(|| rest[start.len()..].trim())
            });
        let like = match like {
            None => None,
            Some(of) => match range(of).filter(|(_, b)| *b < first) {
                Some(of) => Some(of),
                None => {
                    return self.wrong(
                        at,
                        "a bar is the same as one before it, as 'bar 7: = bar 3'",
                    )
                }
            },
        };
        let from = self.bars.len();
        for number in first..=last {
            self.bars.push(Measure {
                number: Some(number),
                meter: own_meter,
                line: at,
                beats: Vec::new(),
                like: like.map(|(a, b)| a + (number - first) % (b - a + 1)),
            });
        }
        self.open = true;
        if like.is_none() && !rest.is_empty() {
            self.beats(at, rest);
            // All of a range are what the line says.
            if last > first && self.bars.len() == from + (last - first) as usize + 1 {
                let beats = self.bars[self.bars.len() - 1].beats.clone();
                for bar in &mut self.bars[from..] {
                    bar.beats = beats.clone();
                }
            }
        }
    }

    /// The beats of a line, in the bar that is open.
    fn beats(&mut self, at: usize, line: &str) {
        let words = match words(line) {
            Ok(words) => words,
            Err(e) => return self.wrong(at, e),
        };
        for (i, word) in words.iter().enumerate() {
            if word == "|" {
                // (One at the start of a line or of the text says nothing new.)
                let new = self.bars.last().is_some_and(|b| !b.beats.is_empty());
                if new && self.bars.last().is_some_and(|b| b.number.is_none()) {
                    self.open = false;
                } else if new && i + 1 < words.len() {
                    let next = "a new bar begins as 'bar 3:' on a line of its own";
                    return self.wrong(at, next);
                }
                continue;
            }
            if !self.open {
                self.bars.push(Measure {
                    line: at,
                    ..Measure::default()
                });
                self.open = true;
            }
            if let Err(e) = self.word(at, word) {
                self.wrong(at, e);
                if self.mistakes.len() >= MOST_MISTAKES {
                    return;
                }
            }
        }
    }

    fn word(&mut self, line: usize, word: &str) -> Result<(), String> {
        let (head, marks) = apart(word);
        let marks = Marks::read(marks).map_err(|e| format!("in '{word}': {e}"))?;
        let Some(bar) = self.bars.last_mut() else {
            return Ok(());
        };
        if bar.like.is_some() {
            return Err("a bar that is the same as another has nothing of its own".to_owned());
        }
        if let Some((string, place)) = head.split_once(':') {
            let note = Written {
                string: read_string(string).ok_or_else(|| what_is(word))?,
                place: read_place(place).ok_or_else(|| what_is(word))?,
                marks,
            };
            let beat = bar.beats.last_mut();
            let beat = beat.filter(|b| b.time != Time::Rest && !b.rested);
            let Some(beat) = beat else {
                return Err(format!(
                    "'{word}' has no length: a beat is a length and then its notes, as 'e {word}'"
                ));
            };
            beat.notes.push(note);
            return Ok(());
        }
        if let Some(times) = head.strip_prefix(['*', '×']) {
            let times = times.parse::<usize>().ok();
            let times = times.filter(|n| (1..=256).contains(n));
            let times = times.ok_or_else(|| format!("'{word}' is as *4: the beat four times"))?;
            let Some(beat) = bar.beats.last().cloned() else {
                return Err(format!("'{word}' stands behind the beat that comes again"));
            };
            bar.beats.extend(std::iter::repeat_n(beat, times - 1));
            return Ok(());
        }
        let time = match head {
            "g" => Time::Grace,
            "r" | "-" | "rest" => match bar.beats.last_mut() {
                // The rest of a beat that is only a length.
                Some(beat) if beat.notes.is_empty() && !beat.rested && beat.is_timed() => {
                    beat.rested = true;
                    return Ok(());
                }
                _ => Time::Rest,
            },
            _ => Time::Of(value::read(head).ok_or_else(|| what_is(word))?),
        };
        if bar.beats.last().is_some_and(|b| b.time == Time::Rest) {
            return Err(
                "an 'r' without a length is the rest of the bar: nothing comes after it".to_owned(),
            );
        }
        bar.beats.push(Beat {
            line,
            time,
            marks,
            notes: Vec::new(),
            rested: false,
        });
        Ok(())
    }

    /// The metre of a bar of the text.
    fn meter_of(&self, own: Option<(u16, u16)>, number: u32, last: Option<Bar>) -> (u16, u16) {
        let known = self.frame.bars.iter().find(|b| b.number == number);
        own.or(self.meter)
            .or(known.map(|b| (b.beats, b.unit)))
            .or(last.map(|b| (b.beats, b.unit)))
            .or(self.frame.bars.last().map(|b| (b.beats, b.unit)))
            .unwrap_or((4, 4))
    }

    /// Puts the bars one after another.
    fn place(&mut self) -> Reading {
        let quarter = self.frame.quarter;
        let mut out = Notes {
            quarter,
            fretboard: self.fretboard.clone(),
            velocity: self.velocity,
            notes: Vec::new(),
            given: Vec::new(),
            bends: Vec::new(),
            open: Vec::new(),
            last: 0,
            grace: Vec::new(),
        };
        let mut bars: Vec<Bar> = Vec::new();
        let mut named: Vec<(u32, u32)> = Vec::new();
        let mut start: u32 = 0;
        if self.bars.is_empty() && self.mistakes.is_empty() {
            self.wrong(1, "there is no bar in the text; one begins as 'bar 1:'");
        }
        let mut measures = std::mem::take(&mut self.bars);
        for i in 0..measures.len() {
            let last = bars.last().copied();
            let next = match last {
                Some(bar) => bar.number + 1,
                None => self.frame.bars.first().map_or(1, |b| b.number),
            };
            let (line, number) = (measures[i].line, measures[i].number.unwrap_or(next));
            let mut wrong = |text: String| {
                self.mistakes.push(Mistake {
                    bar: Some(number),
                    line,
                    text,
                })
            };
            if let Some(like) = measures[i].like {
                // (That one may be like another: it has its beats by now.)
                match measures[..i].iter().find(|b| b.number == Some(like)) {
                    Some(of) => measures[i].beats = of.beats.clone(),
                    None => wrong(format!(
                        "it is to be the same as bar {like}, and that bar is not in this text: \
                         write its beats out"
                    )),
                }
            }
            if last.is_some() && number < next {
                wrong(format!("bar {number} is there already or out of order"));
                break;
            }
            let left_out = last.map_or(0, |_| number - next);
            if left_out as usize + bars.len() >= MOST_BARS {
                wrong(format!("a tab has at most {MOST_BARS} bars"));
                break;
            }
            // Bars that the text leaves out are empty.
            if left_out > 0 {
                self.warnings.push(match left_out {
                    1 => format!("bar {next} is not in the text: it is empty"),
                    _ => format!(
                        "bars {next} to {} are not in the text: they are empty",
                        number - 1
                    ),
                });
                for number in next..number {
                    if start > MOST_TICKS {
                        break;
                    }
                    let (beats, unit) = self.meter_of(None, number, last);
                    let bar = Bar::new(number, beats, unit);
                    start += bar.ticks(quarter);
                    bars.push(bar);
                }
            }
            let (beats, unit) = self.meter_of(measures[i].meter, number, last);
            let bar = Bar::new(number, beats, unit);
            bars.push(bar);
            match named.last_mut().filter(|n| n.1 + 1 == number) {
                Some(last) => last.1 = number,
                None => named.push((number, number)),
            }
            let end = start + bar.ticks(quarter);
            if end > MOST_TICKS {
                self.mistakes.push(Mistake {
                    bar: Some(number),
                    line,
                    text: "the bars are too long all together".to_owned(),
                });
                break;
            }
            self.measure(&mut out, &measures[i], bar, start, end);
            start = end;
            if out.notes.len() > MOST_NOTES {
                let text = format!("a tab has at most {MOST_NOTES} notes");
                self.mistakes.push(Mistake {
                    bar: Some(number),
                    line,
                    text,
                });
            }
            if self.mistakes.len() >= MOST_MISTAKES || out.notes.len() > MOST_NOTES {
                break;
            }
        }
        // (Grace notes with no beat after them end with the text.)
        out.lead(start);
        out.bend();
        let frame = Frame::new(self.fretboard.clone(), quarter, bars);
        let mut order: Vec<usize> = (0..out.notes.len()).collect();
        let key = |n: &TabNote| (n.tick, n.pitch, n.play.string);
        order.sort_by_key(|i| key(&out.notes[*i]));
        let notes: Vec<TabNote> = order.iter().map(|i| out.notes[*i]).collect();
        let mut open_ties = Vec::new();
        for (note, i) in order.iter().enumerate() {
            let Ok(at) = out.open.binary_search_by_key(i, |o| o.0) else {
                continue;
            };
            let (bar, n) = (out.open[at].1, &notes[note]);
            let string = n.play.string;
            open_ties.push(OpenTie { note, bar, string });
            self.warnings.push(format!(
                "bar {bar}: {}(tie) has no note right before it on its string in this text to go \
                 on with: it is struck here",
                name_of(n, &frame)
            ));
        }
        self.warnings.extend(from_nothing(&notes, &frame));
        Reading {
            notes,
            frame,
            named,
            open_ties,
            exact: true,
            sure: 1.0,
            guessed: Vec::new(),
            warnings: std::mem::take(&mut self.warnings),
            tempo: self.tempo,
            title: std::mem::take(&mut self.title),
            artist: std::mem::take(&mut self.artist),
            drawn: Vec::new(),
        }
    }

    fn measure(&mut self, out: &mut Notes, of: &Measure, bar: Bar, start: u32, end: u32) {
        let quarter = out.quarter;
        let mut at = Frac::whole(start as i64);
        let mut filled = false;
        let mut wrong = |line: usize, text: String| {
            self.mistakes.push(Mistake {
                bar: Some(bar.number),
                line,
                text,
            });
        };
        for (i, beat) in of.beats.iter().enumerate() {
            let next = match beat.time {
                Time::Grace => {
                    if beat.notes.is_empty() {
                        wrong(
                            beat.line,
                            "'g' is a grace note: its note comes after it".to_owned(),
                        );
                    }
                    if let Err(e) = out.graces(beat) {
                        wrong(beat.line, e);
                    }
                    continue;
                }
                Time::Rest => {
                    filled = true;
                    Frac::whole(end as i64)
                }
                Time::Of(length) => length.after(at, quarter),
            };
            if next.round() > end as i64 {
                let long = |ticks: i64| in_quarters(Frac::new(ticks, quarter as i64));
                let all = of.beats[i..].iter().fold(at, |at, b| match b.time {
                    Time::Of(length) => length.after(at, quarter),
                    _ => at,
                });
                let text = format!(
                    "the bar is too long: its lengths add up to {} quarters, and it has {}",
                    long(all.round() - start as i64),
                    long((end - start) as i64),
                );
                wrong(beat.line, text);
                return;
            }
            let on = at.round() as u32;
            out.lead(on);
            if let Err(e) = out.beat(beat, at, next, bar.number) {
                wrong(beat.line, e);
            }
            at = next;
        }
        let left = end as i64 - at.round();
        if left > 0 && !filled && !of.beats.is_empty() {
            let long = in_quarters(Frac::new(left, quarter as i64));
            self.warnings.push(format!(
                "bar {} is {long} quarters short: they are a rest at its end",
                bar.number
            ));
        }
    }
}

/// A note's place as the text has it.
fn name_of(n: &TabNote, frame: &Frame) -> String {
    let (key, string) = (pitch::key_name(n.pitch), n.play.string);
    let fret = frame.fretboard.held(n.pitch, &n.play);
    match (fret, harmonic::written(&n.play)) {
        (Some(0), Some(touched)) => format!("{string}:<{touched}>"),
        (Some(fret), _) => format!("{string}:{fret}"),
        (None, _) if string == 0 => format!("?:@{key}"),
        (None, _) => format!("{string}:@{key}"),
    }
}

/// What a hammer, a slide or a shift is reached from is the note before on its string. A
/// warning for each that has none, as far as the text can know: before its first bar there may be
/// one, unless that is the first of all.
fn from_nothing(notes: &[TabNote], frame: &Frame) -> Vec<String> {
    let mut out = Vec::new();
    let from_start = frame.bars.first().is_some_and(|b| b.number <= 1);
    // Where the last note of each string ends, by the string.
    let mut ends: [Option<u32>; MAX_STRINGS + 1] = [None; MAX_STRINGS + 1];
    let mut bars = frame.bars.iter().peekable();
    let mut bar_end = 0;
    let mut number = 1;
    for n in notes {
        while let Some(bar) = bars.next_if(|_| bar_end <= n.tick) {
            bar_end += bar.ticks(frame.quarter);
            number = bar.number;
        }
        let string = n.play.string as usize;
        let way = match n.play.reach {
            Reach::Hammer => "hammer",
            Reach::Slide => "slide",
            Reach::Shift => "shift",
            Reach::Struck => "",
        };
        if !way.is_empty() {
            let place = name_of(n, frame);
            let why = match ends.get(string).copied().flatten() {
                _ if string == 0 => Some("it has no string"),
                None => from_start.then_some("no note comes before it on its string"),
                // (A 32nd of silence is only the way it was played.)
                Some(end) if end + frame.quarter / 8 < n.tick => {
                    Some("the note before it on its string has ended")
                }
                Some(_) => None,
            };
            if let Some(why) = why {
                out.push(format!(
                    "bar {number}: {way} to {place} from nothing: {why}"
                ));
            }
        }
        if let Some(end) = ends.get_mut(string) {
            *end = Some(end.unwrap_or(0).max(n.end()));
        }
    }
    out
}

/// `4 1/2`.
fn in_quarters(long: Frac) -> String {
    let whole = long.numerator().div_euclid(long.denominator());
    let part = long - Frac::whole(whole);
    match (whole, part.is_zero()) {
        (_, true) => whole.to_string(),
        (0, _) => format!("{}/{}", part.numerator(), part.denominator()),
        _ => format!("{whole} {}/{}", part.numerator(), part.denominator()),
    }
}

fn read_string(text: &str) -> Option<u8> {
    match text {
        "?" => Some(0),
        _ => text.parse().ok().filter(|n| (1..=99).contains(n)),
    }
}

fn read_place(text: &str) -> Option<Place> {
    if let Some(key) = text.strip_prefix('@') {
        return pitch::read(key).map(Place::Key);
    }
    if let Some(touched) = text.strip_prefix('<').and_then(|t| t.strip_suffix('>')) {
        let fret: f64 = touched.parse().ok()?;
        let there = harmonic::touch(&mut Play::default(), fret);
        return there.then_some(Place::Touched(fret));
    }
    if is_word(text, "x") {
        return Some(Place::Dead);
    }
    text.parse().ok().map(Place::Fret)
}

/// What to say of a word nobody knows.
fn what_is(word: &str) -> String {
    let (head, _) = apart(word);
    let hint = match head.split_once(':') {
        Some((string, _)) if read_string(string).is_none() => {
            "before the colon is the number of the string, 1 the thinnest"
        }
        Some(_) => "behind the colon is the fret, x, <12> for a natural harmonic, or @E4 for a key",
        None if head.contains(['h', 'p', '/', '\\', 'b', '~', '.', '-'])
            && head.starts_with(|c: char| c.is_ascii_digit()) =>
        {
            "each note has its own length, and how it is played stands in brackets behind it: \
             e 2:5 e 2:7(hammer)"
        }
        None => "a length (w h q e s t x), a note (string:fret), r or *2 was expected",
    };
    format!("'{word}' is not understood: {hint}")
}

/// The notes as they are placed.
struct Notes {
    quarter: u32,
    fretboard: Fretboard,
    velocity: u8,
    notes: Vec<TabNote>,
    /// Whether the length of each was given.
    given: Vec<bool>,
    /// The usual bends, for the lengths the notes have in the end.
    bends: Vec<(usize, BendKind, i16)>,
    /// The ones with a tie to nothing, by their place in the list, with their bars.
    open: Vec<(usize, u32)>,
    /// Where the notes of the last beat begin.
    last: usize,
    /// Grace notes that wait for the beat they lead to.
    grace: Vec<Beat>,
}

impl Notes {
    fn graces(&mut self, beat: &Beat) -> Result<(), String> {
        if beat.notes.iter().any(|n| n.marks.tie) || beat.marks.tie {
            return Err("a grace note has no tie".to_owned());
        }
        self.grace.push(beat.clone());
        // (What is wrong with it is said at once.)
        for note in &beat.notes {
            self.sound(beat, note)?;
        }
        Ok(())
    }

    /// The key and the way of playing of a note.
    fn sound(&self, beat: &Beat, note: &Written) -> Result<(TabNote, Marks), String> {
        let marks = beat.marks.with(&note.marks);
        let (mut play, vel) = marks.play(self.velocity, self.quarter)?;
        play.string = note.string;
        let strings = self.fretboard.strings();
        let known = (1..=strings).contains(&note.string);
        if note.string as usize > MAX_STRINGS || (!known && !matches!(note.place, Place::Key(_))) {
            return Err(match note.string {
                0 => "a note without a string is a key, as ?:@E4".to_owned(),
                n => format!(
                    "there is no string {n}: they are 1 (the thinnest) to {strings}, and a note is \
                     string:fret"
                ),
            });
        }
        let up = |play: &Play| match play.harmonic {
            Harmonic::None => 0,
            _ => overtone(play.partial),
        };
        let fret = match note.place {
            Place::Fret(fret) => fret,
            Place::Dead => {
                play.damp = Damp::Dead;
                0
            }
            Place::Touched(fret) => {
                harmonic::touch(&mut play, fret);
                0
            }
            Place::Key(_) => 0,
        };
        let pitch = match note.place {
            Place::Key(key) => key,
            _ => {
                let key = self.fretboard.pitch(note.string, fret);
                key.and_then(|key| key.checked_add(up(&play)))
                    .filter(|key| *key < 128)
                    .ok_or_else(|| {
                        let most = self.fretboard.frets - self.fretboard.capo;
                        format!(
                            "string {} has the frets 0 to {most}, not {fret}",
                            note.string
                        )
                    })?
            }
        };
        let note = TabNote {
            tick: 0,
            len: 1,
            pitch,
            vel,
            mute: marks.silent,
            play,
        };
        Ok((note, marks))
    }

    /// Places the grace notes that wait, before a beat.
    fn lead(&mut self, on: u32) {
        let waiting = std::mem::take(&mut self.grace);
        let short = (self.quarter / 16).max(1);
        // (Before the first beat of all there is no time to take: they begin with it.)
        let room = on / short;
        let many = (waiting.len() as u32).min(room);
        for (i, beat) in waiting.iter().enumerate() {
            let back = (waiting.len() - i) as u32;
            let tick = on - back.min(many) * short;
            for written in &beat.notes {
                let Ok((mut note, marks)) = self.sound(beat, written) else {
                    continue;
                };
                note.play.grace = true;
                note.tick = tick.saturating_add_signed(marks.at);
                note.len = match marks.len {
                    Some(len) => ticks_of(len, Frac::whole(tick as i64), self.quarter),
                    None => short,
                };
                self.cut(note.play.string, tick);
                self.push(note, &marks);
            }
        }
    }

    /// The notes of the last beat end where a grace note on their string takes its time, if
    /// their own length was not given.
    fn cut(&mut self, string: u8, tick: u32) {
        for (note, given) in self.notes.iter_mut().zip(&self.given).skip(self.last) {
            let here = string > 0 && note.play.string == string && !note.play.grace;
            if here && !given && note.tick < tick && note.end() > tick {
                note.len = tick - note.tick;
            }
        }
    }

    fn push(&mut self, note: TabNote, marks: &Marks) {
        if let Some((kind, cents)) = marks.usual_bend() {
            self.bends.push((self.notes.len(), kind, cents));
        }
        self.notes.push(note);
        self.given.push(marks.len.is_some());
    }

    fn bend(&mut self) {
        for (note, kind, cents) in self.bends.drain(..) {
            let note = &mut self.notes[note];
            note.play.bend = Bend::usual(kind, cents, note.len);
        }
    }

    fn beat(&mut self, beat: &Beat, at: Frac, next: Frac, bar: u32) -> Result<(), String> {
        let on = at.round();
        let mut placed = Vec::new();
        for written in &beat.notes {
            let (mut note, marks) = self.sound(beat, written)?;
            let tick = on + marks.at as i64;
            if tick < 0 {
                return Err("at= goes back before the start".to_owned());
            }
            note.tick = tick as u32;
            note.len = match marks.len {
                Some(len) => ticks_of(len, at, self.quarter),
                None => (next.round() - on).max(1) as u32,
            };
            if marks.tie && self.tie(&note)? {
                continue;
            }
            placed.push((note, marks));
        }
        self.strum(&mut placed);
        if !placed.is_empty() {
            self.last = self.notes.len();
        }
        for (note, marks) in placed {
            if marks.tie {
                self.open.push((self.notes.len(), bar));
            }
            self.push(note, &marks);
        }
        Ok(())
    }

    /// A chord whose strings are struck one after another.
    fn strum(&self, placed: &mut [(TabNote, Marks)]) {
        let mut strings: Vec<u8> = placed.iter().map(|(n, _)| n.play.string).collect();
        strings.sort_unstable();
        for (note, marks) in placed {
            let Some((way, each)) = marks.strum else {
                continue;
            };
            let nth = strings.iter().position(|s| *s == note.play.string);
            let nth = nth.unwrap_or(0);
            // Down is from the thickest string to the thinnest.
            let nth = match way {
                Stroke::Up => nth,
                _ => strings.len() - 1 - nth,
            };
            let most = MAX_LATE as usize;
            note.play.stroke = way;
            note.play.late = (nth * each as usize).min(most) as u16;
        }
    }

    /// Makes the note before on this string longer. False: there is none.
    fn tie(&mut self, note: &TabNote) -> Result<bool, String> {
        let same = |n: &TabNote| match note.play.string {
            0 => n.pitch == note.pitch,
            string => n.play.string == string,
        };
        let Some(i) = self.notes.iter().rposition(same) else {
            return Ok(false);
        };
        let before = &mut self.notes[i];
        // (A 32nd of silence is only the way it was played.)
        if before.end() + self.quarter / 8 < note.tick {
            return Ok(false);
        }
        if before.pitch != note.pitch {
            return Err(
                "a tie goes on with the note before on its string: that is another \
                        fret (or is it a hammer or a slide?)"
                    .to_owned(),
            );
        }
        before.len = note.end().saturating_sub(before.tick).max(1);
        Ok(true)
    }
}

fn ticks_of(len: Length, at: Frac, quarter: u32) -> u32 {
    (len.after(at, quarter).round() - at.round()).max(1) as u32
}
