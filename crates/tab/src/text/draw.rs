//! Writes a tab as people draw it: lines of dashes with numbers on them, the bars as wide as
//! their notes need and even within, so that the spaces say the lengths too.

use cubed_tracker::native::tab::{
    BendKind, Damp, Fretboard, Harmonic, Mark, Reach, Shake, SlideIn, SlideOut, Strike,
};

use super::write::lay;
use super::{pitch, value};
use crate::frac::Frac;
use crate::harmonic;
use crate::stretch::{Bar, Frame, TabNote};

/// How a drawn tab looks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Drawing {
    /// The most letters of a line, if its bars are not wider; 0 for no end.
    pub width: usize,
    /// The letters of the lengths over the strings: with them the rhythm is read back as it was.
    pub lengths: bool,
}

impl Default for Drawing {
    fn default() -> Drawing {
        Drawing {
            width: 80,
            lengths: true,
        }
    }
}

/// What stands at one place of a bar.
#[derive(Clone, Debug, Default)]
struct Place {
    /// Ticks from the bar's start.
    at: u32,
    /// What stands on the strings: its string, what is before the number's column, and the number
    /// with what is behind it.
    on: Vec<(usize, String, String)>,
    /// The strings on which a stroke goes on to the next number.
    slides: Vec<(usize, char)>,
    /// The same from the bar line before to its number here.
    comes: Vec<(usize, char)>,
    palm: bool,
    ring: bool,
    over: Option<&'static str>,
}

/// A bar in letters: the lines over the strings, and those of the strings.
#[derive(Clone, Debug, Default)]
struct Block {
    lengths: Vec<char>,
    marks: [Vec<char>; 3],
    strings: Vec<Vec<char>>,
    wide: usize,
}

pub(super) fn draw(notes: &[TabNote], frame: &Frame, how: &Drawing) -> String {
    let board = &frame.fretboard;
    let mut notes = notes.to_vec();
    notes.sort_by_key(|n| (n.tick, std::cmp::Reverse(n.play.string), n.pitch, n.len));
    let homeless = give_strings(&mut notes, board);
    let names = names(board);
    let bars = places(&notes, frame);

    let mut out = head(board);
    let long = names.iter().map(String::len).max().unwrap_or(0);
    let mut meter = None;
    let mut line: Vec<Block> = Vec::new();
    let flush = |line: &mut Vec<Block>, out: &mut String| {
        if !line.is_empty() {
            system(line, &names, long, how.lengths, out);
            out.push('\n');
            line.clear();
        }
    };
    for (bar, places) in frame.bars.iter().zip(&bars) {
        let room = match how.width {
            0 => usize::MAX,
            width => width.saturating_sub(long + 2).max(8),
        };
        let block = block(places, bar, frame.quarter, board.strings() as usize, room);
        if meter != Some((bar.beats, bar.unit)) {
            flush(&mut line, &mut out);
            out.push_str(&format!("{}/{}\n", bar.beats, bar.unit));
            meter = Some((bar.beats, bar.unit));
        }
        let wide: usize = line.iter().map(|b| b.wide + 1).sum();
        if !line.is_empty() && wide + block.wide > room {
            flush(&mut line, &mut out);
        }
        line.push(block);
    }
    flush(&mut line, &mut out);
    if homeless > 0 {
        out.push_str(&format!(
            "({homeless} notes have no place on these strings)\n"
        ));
    }
    out.truncate(out.trim_end().len());
    out.push('\n');
    out
}

/// Notes without a string get the one where their fret is lowest. How many have none.
fn give_strings(notes: &mut Vec<TabNote>, board: &Fretboard) -> usize {
    let all = notes.len();
    let mut start = 0;
    while start < notes.len() {
        let tick = notes[start].tick;
        let count = notes[start..].partition_point(|n| n.tick == tick);
        let chord = &mut notes[start..start + count];
        let mut used: Vec<u8> = chord.iter().map(|n| n.play.string).collect();
        for note in chord.iter_mut() {
            let fits = board.held(note.pitch, &note.play).is_some();
            if note.play.string != 0 && fits {
                continue;
            }
            let free = (1..=board.strings()).filter(|s| !used.contains(s));
            let fret = |s: &u8| {
                let mut play = note.play;
                play.string = *s;
                board.held(note.pitch, &play)
            };
            let best = free.filter_map(|s| Some((fret(&s)?, s))).min();
            note.play.string = best.map_or(0, |b| b.1);
            used.push(note.play.string);
        }
        start += count;
    }
    notes.retain(|n| n.play.string != 0);
    all - notes.len()
}

/// The names of the strings: `e B G D A E`.
fn names(board: &Fretboard) -> Vec<String> {
    const FLAT: [&str; 12] = [
        "C", "Db", "D", "Eb", "E", "F", "Gb", "G", "Ab", "A", "Bb", "B",
    ];
    let flats = board.tuning.iter().any(|k| matches!(k % 12, 3 | 8 | 10));
    let name = |key: &u8| match flats {
        true => FLAT[*key as usize % 12].to_owned(),
        false => {
            let name = pitch::key_name(*key);
            name.trim_end_matches(|c: char| c.is_ascii_digit() || c == '-')
                .to_owned()
        }
    };
    let mut names: Vec<String> = board.tuning.iter().map(name).collect();
    // (The thin one of two is written small.)
    if names.len() > 1 && names.first() == names.last() {
        names[0] = names[0].to_lowercase();
    }
    names
}

/// The tuning, where the names do not say it, and the capo.
fn head(board: &Fretboard) -> String {
    let mut out = String::new();
    let known = pitch::TUNINGS.iter().find(|t| t.1 == &board.tuning[..]);
    match known {
        Some((name, _)) if matches!(*name, "standard" | "bass" | "7 strings" | "8 strings") => {}
        Some((name, _)) => out.push_str(&format!("Tuning: {name}\n")),
        None => {
            let mut keys: Vec<String> = names(board);
            keys.reverse();
            out.push_str(&format!("Tuning: {}\n", keys.join(" ")));
        }
    }
    if board.capo > 0 {
        out.push_str(&format!("Capo {}\n", board.capo));
    }
    out
}

/// What is to be drawn, bar by bar.
fn places(notes: &[TabNote], frame: &Frame) -> Vec<Vec<Place>> {
    let board = &frame.fretboard;
    let mut out: Vec<Vec<Place>> = Vec::with_capacity(frame.bars.len());
    // The last note of each string: its fret, and where it is.
    let mut last: Vec<Option<(u8, usize, usize)>> = vec![None; board.strings() as usize + 1];
    // The notes that go on over the next bar line, by their strings: their frets and ends.
    let mut held: Vec<Option<(u8, u32)>> = vec![None; board.strings() as usize + 1];
    let mut start = 0;
    for (b, beats) in lay(notes, frame).into_iter().enumerate() {
        out.push(Vec::new());
        // They stand in brackets again where the bar begins.
        let mut again = Place::default();
        for (string, note) in held.iter_mut().enumerate() {
            let first = beats.first().filter(|b| b.at == 0);
            let struck = first.is_some_and(|b| {
                let mut on = b.notes.iter();
                on.any(|(n, _)| n.play.string as usize == string)
            });
            let goes_on = note
                .take()
                .filter(|n| n.1 > start + frame.quarter / 8 && !struck);
            if let Some((fret, end)) = goes_on {
                again
                    .on
                    .push((string - 1, "(".to_owned(), format!("{fret})")));
                last[string] = Some((fret, b, 0));
                *note = Some((fret, end));
            }
        }
        start += frame.bars[b].ticks(frame.quarter);
        for beat in beats {
            let mut place = Place {
                at: beat.at,
                ..Place::default()
            };
            let p = out[b].len() + usize::from(beat.at > 0 && !again.on.is_empty());
            let all = |has: fn(&TabNote) -> bool| beat.notes.iter().any(|(n, _)| has(n));
            place.palm = all(|n| n.play.damp == Damp::Palm);
            place.ring = all(|n| n.play.ring);
            place.over = beat.notes.iter().find_map(|(n, _)| match n.play.harmonic {
                Harmonic::Pinch => Some("P.H."),
                Harmonic::Artificial | Harmonic::Tapped => Some("A.H."),
                _ => None,
            });
            for (note, _) in &beat.notes {
                let string = note.play.string as usize;
                let Some(fret) = board.held(note.pitch, &note.play) else {
                    continue;
                };
                // Grace notes stand right before.
                let mut before = String::new();
                let mut from = last[string].map(|l| l.0);
                for grace in beat
                    .graces
                    .iter()
                    .filter(|g| g.play.string == note.play.string)
                {
                    if let Some(fret) = board.held(grace.pitch, &grace.play) {
                        before.push_str(&format!("g{fret}"));
                        from = Some(fret);
                    }
                }
                let up = from.is_none_or(|from| from <= fret);
                let slid = matches!(note.play.reach, Reach::Slide | Reach::Shift);
                let sign = if up { '/' } else { '\\' };
                match note.play.reach {
                    Reach::Hammer => before.push(if up { 'h' } else { 'p' }),
                    Reach::Slide | Reach::Shift if !before.is_empty() => before.push(sign),
                    _ => {}
                }
                if slid && before.is_empty() {
                    // (Nothing leads from a note to another at the same place.)
                    let from = last[string].filter(|l| l.1 + 1 >= b);
                    let from = from.and_then(|(_, bar, at)| Some((bar, out[bar].get_mut(at)?)));
                    if let Some((bar, place_before)) = from {
                        place_before.slides.push((string, sign));
                        if bar < b {
                            place.comes.push((string, sign));
                        }
                    }
                }
                match note.play.slide_in {
                    SlideIn::Below => before.push('/'),
                    SlideIn::Above => before.push('\\'),
                    SlideIn::None => {}
                }
                let text = number(note, fret, &mut before);
                // (A bend or a slide has done its way by then.)
                held[string] = note.play.bend.is_none().then_some((fret, note.end()));
                place.on.push((string - 1, before, text));
                last[string] = Some((fret, b, p));
            }
            if place.at == 0 {
                place.on.append(&mut again.on);
            } else if !again.on.is_empty() {
                out[b].push(std::mem::take(&mut again));
            }
            if !place.on.is_empty() {
                out[b].push(place);
            }
        }
        if !again.on.is_empty() {
            out[b].push(again);
        }
    }
    out
}

/// A number with what stands behind it: `7b9r7`, `5~`, `x`. What stands before it goes before its
/// column, as in `t12`, `(5)` and `<12>`.
fn number(note: &TabNote, fret: u8, before: &mut String) -> String {
    let play = &note.play;
    if play.damp == Damp::Dead {
        return "x".to_owned();
    }
    let mut out = String::new();
    if play.strike == Strike::Tap {
        before.push('t');
    }
    let touched = harmonic::written(play).filter(|_| fret == 0);
    match (touched, play.mark) {
        // (The nearest fret, as people write it.)
        (Some(over), _) => {
            let over: f64 = over.parse().unwrap_or(12.0);
            before.push('<');
            out.push_str(&format!("{}>", over.round()));
        }
        (None, Mark::Ghost) => {
            before.push('(');
            out.push_str(&format!("{fret})"));
        }
        (None, _) => out.push_str(&fret.to_string()),
    }
    if !play.bend.is_none() {
        out.push_str(&bend(note, fret));
    }
    if play.trill != 0 {
        let to = (fret as i32 + play.trill as i32).max(0);
        out.push_str(&format!("tr({to})"));
    }
    if play.vibrato != Shake::None {
        out.push('~');
    }
    match play.slide_out {
        SlideOut::Up => out.push('/'),
        SlideOut::Down => out.push('\\'),
        SlideOut::None => {}
    }
    out
}

fn bend(note: &TabNote, fret: u8) -> String {
    let points = note.play.bend.points();
    let top = points.iter().map(|p| p.cents).max().unwrap_or(0);
    let low = points.iter().map(|p| p.cents).min().unwrap_or(0);
    if top <= 0 || -low > top {
        return "\\/".to_owned();
    }
    let kind = match note.play.bend.named(note.len) {
        Some((kind, _)) => kind,
        // Which of them it is most like.
        None => {
            let ends = points.last().map_or(0, |p| p.cents);
            let starts = points[0].cents;
            match (starts * 2 > top, ends * 2 < top) {
                (true, true) => BendKind::PrebendRelease,
                (true, false) => BendKind::Prebend,
                (false, true) => BendKind::Release,
                (false, false) => BendKind::Bend,
            }
        }
    };
    let to = match top {
        50 => "1/4".to_owned(),
        150 => "3/4".to_owned(),
        _ => (fret as i32 + (top as i32 + 50) / 100)
            .max(fret as i32 + 1)
            .to_string(),
    };
    match kind {
        BendKind::Prebend => format!("pb{to}"),
        BendKind::PrebendRelease => format!("pb{to}r{fret}"),
        BendKind::Release => format!("b{to}r{fret}"),
        _ => format!("b{to}"),
    }
}

fn common(a: u32, b: u32) -> u32 {
    if b == 0 {
        a
    } else {
        common(b, a % b)
    }
}

/// Where the places of a bar are drawn, and how wide it is.
fn columns(places: &[Place], ticks: u32, quarter: u32, room: usize) -> (Vec<usize>, usize) {
    // Before a number stands what leads to it, and a dash.
    let before = |p: &Place| p.on.iter().map(|o| o.1.len()).max().unwrap_or(0);
    let long = |p: &Place| p.on.iter().map(|o| o.2.len()).max().unwrap_or(1).max(1);
    let lead = places
        .first()
        .map_or(1, |p| if p.at == 0 { before(p).max(1) } else { 1 });
    let need: Vec<(u32, usize)> = places
        .iter()
        .enumerate()
        .map(|(i, p)| match places.get(i + 1) {
            Some(next) => (next.at - p.at, long(p) + before(next).max(1)),
            None => (ticks.saturating_sub(p.at).max(1), long(p) + 1),
        })
        .collect();
    // Even steps, small enough for every place: eighths, or finer where there is something.
    let mut step = common(ticks, quarter / 2).max(1);
    for p in places {
        step = common(step, p.at);
    }
    let finest = quarter / 24;
    if step >= finest.max(1) {
        let wide = |(long, need): &(u32, usize)| need.div_ceil((long / step).max(1) as usize);
        let first = places.first().filter(|p| p.at > 0);
        let first = first.map_or(1, |p| before(p).div_ceil((p.at / step).max(1) as usize));
        let wide = need.iter().map(wide).max().unwrap_or(1).max(first);
        // (A quarter has four columns at least.)
        let wide = wide.max((4 * step as usize).div_ceil(quarter.max(1) as usize));
        let all = lead + (ticks / step) as usize * wide;
        if all <= room {
            let at = places.iter().map(|p| lead + (p.at / step) as usize * wide);
            return (at.collect(), all);
        }
    }
    // Too wide for a line: each as wide as it must be, and a little more for the longer ones.
    let mut at = lead + places.first().map_or(0, |p| usize::from(p.at > 0) * 2);
    let mut out = Vec::with_capacity(places.len());
    for (long, need) in need {
        out.push(at);
        at += need + (long * 2 / quarter.max(1)).min(4) as usize;
    }
    (out, at.max(8))
}

fn put(line: &mut Vec<char>, at: usize, text: &str, blank: char) {
    for (i, c) in text.chars().enumerate() {
        if line.len() <= at + i {
            line.resize(at + i + 1, blank);
        }
        line[at + i] = c;
    }
}

fn block(places: &[Place], bar: &Bar, quarter: u32, strings: usize, room: usize) -> Block {
    let ticks = bar.ticks(quarter);
    let (at, wide) = columns(places, ticks, quarter, room);
    let mut out = Block {
        strings: vec![vec!['-'; wide]; strings],
        wide,
        ..Block::default()
    };
    let part = |from: u32, to: u32| {
        let place = Frac::whole(from as i64);
        value::any_step(place, to, quarter, "").0
    };
    if let Some(first) = places.first().filter(|p| p.at > 0) {
        put(
            &mut out.lengths,
            0,
            &format!("({})", part(0, first.at)),
            ' ',
        );
    }
    for (i, place) in places.iter().enumerate() {
        let next = places.get(i + 1);
        let end = next.map_or(ticks, |n| n.at);
        put(&mut out.lengths, at[i], &part(place.at, end), ' ');
        for (string, before, text) in &place.on {
            put(
                &mut out.strings[*string],
                at[i] - before.len().min(at[i]),
                before,
                '-',
            );
            put(&mut out.strings[*string], at[i], text, '-');
        }
        for (string, sign) in &place.comes {
            out.strings[string - 1][..at[i]].fill(*sign);
        }
        for (string, sign) in &place.slides {
            let on = place.on.iter().find(|o| o.0 + 1 == *string);
            let from = at[i] + on.map_or(1, |o| o.2.len());
            // To the next number of the string, or the bar's end.
            let later = places.iter().zip(&at).skip(i + 1);
            let to = later
                .clone()
                .find(|(p, _)| p.on.iter().any(|o| o.0 + 1 == *string));
            let to = to.map_or(wide, |(_, at)| *at);
            let line = &mut out.strings[string - 1];
            line[from.min(to)..to].fill(*sign);
        }
        for (m, (on, name)) in [
            (place.palm, "PM"),
            (place.ring, "let ring"),
            (place.over.is_some(), place.over.unwrap_or("")),
        ]
        .into_iter()
        .enumerate()
        {
            if !on {
                continue;
            }
            let was = |p: &Place| match m {
                0 => p.palm,
                1 => p.ring,
                _ => p.over == place.over,
            };
            let goes_on = next.is_some_and(was);
            let first = i == 0 || !was(&places[i - 1]);
            let to = if goes_on { at[i + 1] } else { at[i] + 1 };
            let line = &mut out.marks[m];
            if first {
                put(line, at[i], name, ' ');
            }
            while line.len() < to {
                line.push('-');
            }
        }
    }
    out
}

/// Bars beside each other.
fn system(bars: &[Block], names: &[String], long: usize, lengths: bool, out: &mut String) {
    let over = |of: &dyn Fn(&Block) -> &Vec<char>| -> Option<String> {
        let mut line = " ".repeat(long + 1);
        for bar in bars {
            let text: String = of(bar).iter().take(bar.wide + 1).collect();
            let gap = bar.wide + 1 - text.chars().count();
            line.push_str(&text);
            line.push_str(&" ".repeat(gap));
        }
        let line = line.trim_end();
        (!line.is_empty()).then(|| format!("{line}\n"))
    };
    for m in 0..3 {
        out.extend(over(&|b| &b.marks[m]));
    }
    if lengths {
        out.extend(over(&|b| &b.lengths));
    }
    for (i, name) in names.iter().enumerate() {
        out.push_str(&format!("{name:long$}|"));
        for bar in bars {
            let line = &bar.strings[i];
            out.extend(line.iter().take(bar.wide));
            out.push('|');
        }
        out.push('\n');
    }
}
