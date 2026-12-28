//! Reads a tab as people draw it: lines of dashes with numbers on them.
//!
//! The numbers and the signs between them say what is played, and mostly nothing says how long:
//! that is guessed from the spaces ([`spacing`]), unless letters of lengths or a count stand by
//! the strings. What was guessed is told, with a figure of how sure it is.

mod around;
mod bars;
mod lines;
mod spacing;
mod strings;

use cubed_tracker::native::tab::{
    Bend, Damp, Fretboard, Harmonic, Mark, Reach, Shake, Strike, MAX_FRET,
};

use self::around::{Count, Head, Over};
use self::bars::{Drawn, Found, Hit, Reader};
use self::lines::{Line, System};
use self::spacing::{Columns, Fit, Usual, METERS};
use super::{marks, DrawnBar, Reading, TextError};
use crate::frac::Frac;
use crate::harmonic;
use crate::stretch::{Bar, Frame, TabNote, VELOCITY};

/// The longest text: the words around some hundred pages of tab.
const MOST_TEXT: usize = 1 << 20;
const MOST_BARS: usize = 4096;
const MOST_NOTES: usize = 262_144;
/// (4096 patterns of 256 rows.)
const MOST_TICKS: u32 = 4096 * 256 * 240;
/// The bars by which the metre is guessed.
const HEARD: usize = 96;

/// Notes that are drawn below each other.
#[derive(Clone, Debug)]
struct Column {
    /// From the bar's start, on its line, and in the text's letters.
    from: usize,
    at: usize,
    letter: usize,
    hits: Vec<Hit>,
    /// Grace notes that lead to it, with their letters.
    graces: Vec<(usize, Hit)>,
}

/// A bar with all that is known of it.
#[derive(Clone, Debug)]
struct Measure {
    columns: Vec<Column>,
    width: usize,
    /// The first line of its system, and its first column there.
    line: usize,
    at: usize,
    same: bool,
    /// The places that letters say, and how long they are all together, in quarters.
    letters: Option<(Vec<Frac>, Frac)>,
    /// The places that a count says, in beats.
    count: Option<Vec<Frac>>,
}

impl Measure {
    fn columns(&self) -> Columns {
        let at: Vec<usize> = self.columns.iter().map(|c| c.from).collect();
        // What each number takes more than one column. (One with much behind it may reach under the
        // next of another string.)
        let (mut more, mut next) = (0, 0);
        let thin = self.columns.iter().map(|c| {
            let here = c.from.saturating_sub(more).max(next);
            let long = c.hits.iter().map(|h| h.to - h.from).max();
            more = c.from - here.min(c.from) + long.unwrap_or(1).saturating_sub(1);
            next = here + 1;
            here
        });
        let thin: Vec<usize> = thin.collect();
        let is_same = more == 0;
        // Some put `<12>` where others put its first digit.
        let sign = |c: &Column| usize::from(c.hits.iter().all(|h| h.sign));
        let early: Vec<usize> = self.columns.iter().map(|c| c.from - sign(c)).collect();
        let is_early = early != at && early.windows(2).all(|e| e[0] < e[1]);
        Columns {
            at,
            width: self.width,
            thin: (!is_same).then(|| (thin, self.width.saturating_sub(more))),
            early: is_early.then_some(early),
        }
    }
}

/// None: there are no strings in the text.
pub(super) fn read(text: &str, frame: &Frame) -> Option<Result<Reading, TextError>> {
    if text.len() > MOST_TEXT {
        let dashes = text
            .lines()
            .take(10_000)
            .filter(|l| l.contains("---"))
            .count();
        return (dashes > 3).then(|| Err(TextError::one("the text is too long for a tab")));
    }
    let ends: &[char] = if text.contains('\n') {
        &['\n']
    } else {
        &['\r']
    };
    let lines = text
        .split(ends)
        .map(|l| Line::new(l.trim_end_matches('\r')));
    let lines: Vec<Line> = lines.collect();
    let systems = lines::systems(&lines);
    if systems.is_empty() {
        return None;
    }
    Some(tab(&lines, &systems, frame))
}

fn tab(lines: &[Line], systems: &[System], frame: &Frame) -> Result<Reading, TextError> {
    let mut head = Head::default();
    let mut string = systems.iter().flatten().map(|s| s.line).peekable();
    for (i, line) in lines.iter().enumerate() {
        if string.next_if_eq(&i).is_none() {
            head.line(i, line);
        }
    }
    let mut said = lines.iter().filter(|l| !l.is_blank());
    if let Some(first) = said.next() {
        head.first(first, said.next());
    }
    let strung = strings::strung(systems, &head, &frame.fretboard);
    let capo = head.capo.unwrap_or(0);
    let mut reader = Reader::new((MAX_FRET - capo).min(29));
    let mut first: Vec<usize> = Vec::with_capacity(systems.len() + 1);
    for system in systems {
        first.push(reader.bars.len());
        if reader.bars.len() >= MOST_BARS {
            return Err(TextError::one("a tab has at most 4096 bars"));
        }
        reader.system(lines, system, &strung.strings(system));
        for string in system {
            let tail = &lines[string.line].letters[string.end..];
            head.again |= around::is_times(&tail.iter().collect::<String>().to_lowercase());
        }
    }
    reader.finish();
    first.push(reader.bars.len());

    let mut measures: Vec<Measure> = Vec::with_capacity(reader.bars.len());
    let mut chords = false;
    let mut counted = None;
    let mut end = 0;
    for (n, system) in systems.iter().enumerate() {
        let (top, bottom) = (system[0].line, system[system.len() - 1].line);
        let next = systems.get(n + 1).map_or(lines.len(), |s| s[0].line);
        // The lines right over it and right under it.
        let written = |i: &usize| !lines[*i].is_blank();
        let over: Vec<usize> = (end..top).rev().take_while(written).take(4).collect();
        let under: Vec<usize> = (bottom + 1..next).take_while(written).take(3).collect();
        // (Those between two systems are over the second one.)
        let shared = next < lines.len() && under.len() == next - bottom - 1;
        chords |= over.iter().any(|i| around::is_chords(&lines[*i]));

        let bars = &reader.bars[first[n]..first[n + 1]];
        let own = bars.iter().map(|bar| measure(bar, top, &lines[top]));
        let mut own: Vec<Measure> = own.collect();
        for i in over.iter().chain(under.iter().filter(|_| !shared)) {
            mark(&mut own, &lines[*i]);
        }
        for i in over.iter().chain(&under) {
            counted = counted.or(lengths(&mut own, &lines[*i]));
        }
        measures.extend(own);
        end = bottom + 1;
    }
    let mut warnings = Vec::new();
    if let Some((tuning, others)) = strings::retuned(systems) {
        let number = frame.bars.first().map_or(1, |b| b.number);
        let mut kinds: Vec<(&str, Vec<u32>)> = Vec::new();
        for (system, other) in &others {
            let bars = first[*system]..first[*system + 1];
            let bars = bars.map(|b| number + b as u32);
            match kinds.iter_mut().find(|k| k.0 == other) {
                Some(kind) => kind.1.extend(bars),
                None => kinds.push((other, bars.collect())),
            }
        }
        for (other, bars) in kinds.iter().filter(|k| !k.1.is_empty()) {
            let (named, is) = (bars_named(bars), if bars.len() == 1 { "is" } else { "are" });
            let named = named[..1].to_uppercase() + &named[1..];
            warnings.push(format!(
                "{named} {is} written for the tuning {other}, and the first for {tuning}: a track has \
                 one, so the frets stay and all sounds as in {tuning}"
            ));
        }
    }
    head.again |= reader.bars.iter().any(|b| b.repeat);
    measures.truncate(MOST_BARS);
    // (One long bar with a line at its end has none within it.)
    let closed = |s: &System| lines[s[0].line].letters.get(s[0].end - 1) == Some(&'|');
    let lined = reader.bars.len() > systems.len()
        || systems.iter().any(closed) && reader.bars.iter().all(|b| b.width <= 40);
    Tab {
        measures,
        strung,
        capo,
        head,
        found: reader.found,
        chords,
        counted,
        lined,
        frame,
        guessed: Vec::new(),
        warnings,
    }
    .reading()
}

/// The numbers of a bar in columns.
fn measure(bar: &Drawn, line: usize, first: &Line) -> Measure {
    let mut hits = bar.hits.clone();
    hits.sort_by_key(|h| (h.from, h.string));
    let mut columns: Vec<Column> = Vec::new();
    for hit in hits {
        let with = columns.last_mut().filter(|c| {
            let first = &c.hits[0];
            let two = |h: &Hit| h.to > h.from + 1 && h.fret > 9;
            // (A 9 under the second digit of a 10 is struck with it.)
            let right = hit.from == c.from + 1 && c.hits.iter().any(two) && hit.fret < 10;
            (hit.from == first.from || right) && c.hits.iter().all(|h| h.string != hit.string)
        });
        match with {
            Some(column) => column.hits.push(hit),
            None => columns.push(Column {
                from: hit.from,
                at: hit.at,
                letter: first.letter_of(hit.at),
                hits: vec![hit],
                graces: Vec::new(),
            }),
        }
    }
    // A grace note takes no place of its own.
    let mut all = std::mem::take(&mut columns).into_iter().peekable();
    let mut graces: Vec<(usize, Hit)> = Vec::new();
    while let Some(mut column) = all.next() {
        if column.hits.iter().all(|h| h.play.grace) && all.peek().is_some() {
            graces.extend(column.hits.iter().map(|h| (column.letter, *h)));
            continue;
        }
        column.graces = std::mem::take(&mut graces);
        columns.push(column);
    }
    Measure {
        columns,
        width: bar.width,
        line,
        at: bar.at,
        same: bar.same,
        letters: None,
        count: None,
    }
}

/// What the marks of a line do to the notes of a system.
fn mark(bars: &mut [Measure], line: &Line) {
    for span in around::spans(line) {
        let columns = bars.iter_mut().flat_map(|b| &mut b.columns);
        let to = match span.what {
            // (Drawn over its note, or a little beside it.)
            Over::Tap | Over::Accent => span.to + 1,
            _ => span.to,
        };
        let from = match span.what {
            Over::Hammer => span.from + 1,
            _ => span.from.saturating_sub(usize::from(to > span.to)),
        };
        if span.what == Over::Hammer {
            if let Some(column) = { columns }.find(|c| c.at >= from) {
                let hits = column.hits.iter_mut();
                hits.for_each(|h| h.play.reach = Reach::Hammer);
            }
            continue;
        }
        for hit in columns
            .filter(|c| (from..=to).contains(&c.at))
            .flat_map(|c| &mut c.hits)
        {
            let play = &mut hit.play;
            let plain = play.harmonic == Harmonic::None;
            match span.what {
                Over::Palm if play.damp == Damp::Open => play.damp = Damp::Palm,
                Over::Ring => play.ring = true,
                Over::Natural if plain => {
                    if harmonic::touch(play, hit.fret as f64) {
                        hit.fret = 0;
                    }
                }
                Over::Pinch if plain => (play.harmonic, play.partial) = (Harmonic::Pinch, 2),
                Over::Artificial if plain => {
                    (play.harmonic, play.partial) = (Harmonic::Artificial, 2);
                }
                Over::Vibrato if play.vibrato == Shake::None => play.vibrato = Shake::Slight,
                Over::Tap => play.strike = Strike::Tap,
                Over::Accent => play.mark = Mark::Accent,
                _ => {}
            }
        }
    }
    // `full` over the bend it belongs to.
    for (at, cents) in around::heights(line) {
        let hits = bars
            .iter_mut()
            .flat_map(|b| &mut b.columns)
            .flat_map(|c| &mut c.hits);
        let bent = hits.filter(|h| matches!(h.bend, Some((_, None))));
        let near = bent.min_by_key(|h| h.at.abs_diff(at));
        if let Some(hit) = near.filter(|h| h.at <= at + 3 && at <= h.at + 6) {
            hit.bend = hit.bend.map(|(kind, _)| (kind, Some(cents)));
        }
    }
}

/// Letters of lengths or a count, given to the bars whose columns they stand by. How many beats a
/// count goes to that is by none.
fn lengths(bars: &mut [Measure], line: &Line) -> Option<Frac> {
    if let Some(said) = around::letters(line) {
        // For each bar the places of its columns, if there is a letter by each and no other.
        let of = |bar: &Measure| -> Option<(Vec<Frac>, Frac)> {
            let inside = |l: &&around::Letter| l.at + 1 >= bar.at && l.at < bar.at + bar.width;
            let mut columns = bar.columns.iter();
            let (mut at, mut places) = (Frac::ZERO, Vec::new());
            for letter in said.iter().filter(inside) {
                if !letter.rest {
                    let column = columns.next()?;
                    if column.at.abs_diff(letter.at) > 1 {
                        return None;
                    }
                    places.push(at);
                }
                at = at + letter.long;
            }
            (columns.next().is_none() && !places.is_empty()).then_some((places, at))
        };
        let found: Vec<_> = bars.iter().map(of).collect();
        let count = |b: &Measure| b.columns.len();
        let all: usize = bars.iter().map(count).sum();
        let read = bars.iter().zip(&found).filter(|(_, f)| f.is_some());
        let read: usize = read.map(|(b, _)| count(b)).sum();
        // (A line of the chord E is letters too: more must fit.)
        let same = said.windows(2).all(|s| s[0].long == s[1].long);
        let need = if same { 0.95 } else { 0.6 };
        if all > 1 && read as f64 >= need * all as f64 {
            for (bar, found) in bars.iter_mut().zip(found) {
                bar.letters = bar.letters.take().or(found);
            }
        }
        return None;
    }
    let said = around::count(line)?;
    let beats = said.last().map(|s| s.1.to_f64() as i64 + 1);
    let beside = |said: &Count, at: usize| -> Option<Frac> {
        let i = said.partition_point(|s| s.0 < at);
        let near = [i.checked_sub(1), Some(i)].into_iter().flatten();
        let near = near.filter_map(|i| said.get(i));
        let near = near.min_by_key(|s| s.0.abs_diff(at))?;
        (near.0.abs_diff(at) <= 1).then_some(near.1)
    };
    let mut used = false;
    for bar in bars {
        let inside = |s: &&(usize, Frac)| s.0 + 1 >= bar.at && s.0 < bar.at + bar.width;
        let own: Count = said.iter().filter(inside).copied().collect();
        if own.first().is_none_or(|s| !s.1.is_zero()) || bar.columns.is_empty() {
            continue;
        }
        // One that stands between two signs is between their beats.
        let place = |c: &Column| -> Option<Frac> {
            if let Some(at) = beside(&own, c.at) {
                return Some(at);
            }
            let i = own.partition_point(|s| s.0 < c.at);
            let a = own.get(i.checked_sub(1)?)?;
            let next = Frac::whole(a.1.to_f64() as i64 + 1);
            let b = own.get(i).copied();
            let b = b.unwrap_or((bar.at + bar.width, next));
            if b.0 <= a.0 || b.1 <= a.1 {
                return None;
            }
            let part = (c.at - a.0) as f64 / (b.0 - a.0) as f64;
            let at = a.1.to_f64() + part * (b.1 - a.1).to_f64();
            Some(Frac::new((at * 4.0).round() as i64, 4))
        };
        let places: Option<Vec<Frac>> = bar.columns.iter().map(place).collect();
        let places = places.filter(|p| p.windows(2).all(|p| p[0] < p[1]));
        used |= places.is_some();
        bar.count = bar.count.take().or(places);
    }
    beats.filter(|_| !used).map(|beats| {
        // (Nobody counts the eighths of 4/4 to eight and those of 6/8 to three.)
        Frac::new(beats, if beats > 5 { 2 } else { 1 })
    })
}

/// All that was found, on the way to notes.
struct Tab<'a> {
    measures: Vec<Measure>,
    strung: strings::Strung,
    capo: u8,
    head: Head,
    /// The beats of a bar by a count that no bar has.
    counted: Option<Frac>,
    found: Found,
    chords: bool,
    /// Some system has a bar line within it.
    lined: bool,
    frame: &'a Frame,
    guessed: Vec<String>,
    warnings: Vec<String>,
}

/// `bar 3`, `bars 3, 5 and 7-9`.
fn bars_named(bars: &[u32]) -> String {
    let mut runs: Vec<(u32, u32)> = Vec::new();
    for bar in bars {
        match runs.last_mut().filter(|r| r.1 + 1 == *bar) {
            Some(run) => run.1 = *bar,
            None => runs.push((*bar, *bar)),
        }
    }
    let more = runs.len().saturating_sub(8);
    let mut words: Vec<String> = runs
        .iter()
        .take(8)
        .map(|(a, b)| {
            if a == b {
                a.to_string()
            } else {
                format!("{a}-{b}")
            }
        })
        .collect();
    if more > 0 {
        words.push(format!("{more} more"));
    }
    let last = words.pop().unwrap_or_default();
    match (bars.len(), words.is_empty()) {
        (1, _) => format!("bar {last}"),
        (_, true) => format!("bars {last}"),
        _ => format!("bars {} and {last}", words.join(", ")),
    }
}

impl Tab<'_> {
    fn first_bar(&self) -> u32 {
        self.frame.bars.first().map_or(1, |b| b.number)
    }

    /// The metre of a tab that does not say it, and how sure that is at most.
    fn meter(&self, columns: &[Columns], lead: usize) -> ((u16, u16), f32) {
        // Of what letters or a count add up to, the most frequent.
        let mut sums: Vec<(Frac, usize)> = Vec::new();
        for bar in &self.measures {
            let sum = match (&bar.letters, &bar.count) {
                (Some((_, long)), _) => *long,
                // (Nobody counts the eighths of 4/4 to eight and those of 6/8 to three.)
                (None, Some(count)) => {
                    let beats = count.last().map_or(0, |c| c.to_f64() as i64 + 1);
                    Frac::new(beats, if beats > 5 { 2 } else { 1 })
                }
                _ => continue,
            };
            let room = sums.len() < 32;
            match sums.iter_mut().find(|s| s.0 == sum) {
                Some(s) => s.1 += 1,
                None if room => sums.push((sum, 1)),
                None => {}
            }
        }
        // (A count that stands beside its notes still says how many beats a bar has.)
        let counted = self.counted.filter(|_| sums.is_empty());
        sums.extend(counted.map(|beats| (beats, 1)));
        if let Some((sum, _)) = sums.iter().max_by_key(|s| (s.1, s.0)) {
            let of = |beats: i64, unit: u16| (Frac::whole(beats), (beats as u16, unit));
            let half = *sum + *sum;
            for (long, meter) in [of(4, 4), of(3, 4), of(2, 4), of(5, 4), of(6, 4)] {
                if *sum == long {
                    return (meter, 0.95);
                }
            }
            if half.denominator() == 1 && (5..=15).contains(&half.numerator()) {
                return ((half.numerator() as u16, 8), 0.95);
            }
        }
        let with = columns.iter().filter(|c| !c.at.is_empty()).take(HEARD);
        let with: Vec<&Columns> = with.collect();
        // One bar says nothing of the metre, two that there are three beats, and more of them the
        // rarer ones.
        let (known, sure) = match with.len() {
            0 | 1 => return ((4, 4), 0.6),
            2 => (3, 0.75),
            3 => (METERS.len(), 0.85),
            _ => (METERS.len(), 0.95),
        };
        let odder = 1.0 + 1.0 / with.len() as f64;
        let usual = Usual { lead, wide: None };
        let cost = |meter: (u16, u16)| -> f64 {
            // (What does not fit at all is as bad as a very odd bar.)
            let cost = |c: &&Columns| {
                let fit = spacing::fit(c, meter, usual);
                fit.map_or(1.5, |f| (f.cost + spacing::unusual(f.wide)).min(1.5))
            };
            with.iter().map(cost).sum::<f64>() / with.len().max(1) as f64
        };
        let all = METERS
            .iter()
            .take(known)
            .map(|(meter, odd)| (cost(*meter) + odd * odder, *meter));
        let best = all.min_by(|a, b| a.0.total_cmp(&b.0));
        (best.map_or((4, 4), |b| b.1), sure)
    }

    /// The metre that the text says for a line.
    fn told(&self, line: usize) -> Option<(u16, u16)> {
        let told = &self.head.meters;
        let last = told.iter().rev().find(|m| m.0 <= line).or(told.first());
        last.map(|m| m.1)
    }

    fn reading(mut self) -> Result<Reading, TextError> {
        let columns: Vec<Columns> = self.measures.iter().map(Measure::columns).collect();
        let lead = spacing::usual_lead(&columns);
        let (guess, most) = match self.head.meters.first() {
            Some(told) => (told.1, 1.0),
            None => self.meter(&columns, lead),
        };
        if self.strung.guessed {
            let called = self.strung.called();
            self.guessed
                .push(format!("The strings are those of {called}"));
        }
        let meters: Vec<(u16, u16)> = self
            .measures
            .iter()
            .map(|m| self.told(m.line).unwrap_or(guess))
            .collect();

        // Once alone, and once knowing how wide the others are.
        let mut usual = Usual { lead, wide: None };
        let fits = |usual: Usual| -> Vec<Option<Fit>> {
            let all = columns.iter().zip(&meters);
            all.map(|(c, m)| spacing::fit(c, *m, usual)).collect()
        };
        let alone = fits(usual);
        usual.wide = spacing::usual_width(&alone);
        let fits = if usual.wide.is_some() {
            fits(usual)
        } else {
            alone
        };
        self.notes(&columns, &meters, fits, usual, most)
    }

    fn notes(
        mut self,
        columns: &[Columns],
        meters: &[(u16, u16)],
        fits: Vec<Option<Fit>>,
        usual: Usual,
        most: f32,
    ) -> Result<Reading, TextError> {
        let quarter = self.frame.quarter;
        let mut bars: Vec<Bar> = Vec::new();
        let mut drawn: Vec<DrawnBar> = Vec::new();
        let mut events: Vec<Vec<(u32, u32)>> = Vec::with_capacity(columns.len());
        let (mut start, mut number) = (0u32, self.first_bar());
        let (mut sure, mut struck) = (0.0f64, 0usize);
        let mut told = Told::default();
        for (i, (measure, fit)) in self.measures.iter().zip(fits).enumerate() {
            let mut meter = meters[i];
            let quarters = |m: (u16, u16)| Frac::new(4 * m.0 as i64, m.1.max(1) as i64);
            let count = measure.columns.len();
            if let Some(before) = bars.last().filter(|_| measure.same && count == 0) {
                meter = (before.beats, before.unit);
            }
            let mut is_said = false;
            let mut bar_sure = fit.as_ref().map_or(0.1, spacing::sure);
            let mut places = Vec::new();
            let said = said_places(measure, meter);
            match said {
                Some(said) if said.last().is_none_or(|p| *p < quarters(meter)) => {
                    (places, is_said, bar_sure) = (said, true, 0.95);
                }
                Some(_) => told.wrong.push(number),
                None => {}
            }
            if !is_said {
                bar_sure = bar_sure.min(most);
                let first = i == 0 && self.is_narrow();
                let short = short_bar(&columns[i], meter, usual).filter(|_| first);
                if let Some(short) = short {
                    // A first bar that is only its end.
                    meter = short;
                    let fit = spacing::fit(&columns[i], short, usual);
                    places = fit.map_or_else(Vec::new, |f| f.places);
                    told.short = Some(short);
                }
                if places.len() != count {
                    let times = match fit {
                        Some(_) if self.lined => 1,
                        _ => times(&columns[i], meter),
                    };
                    let fit = match times {
                        1 => fit,
                        _ => {
                            meter.0 = meter.0.saturating_mul(times).min(255);
                            told.long.push(number);
                            spacing::fit(&columns[i], meter, usual)
                        }
                    };
                    match fit {
                        Some(fit) => {
                            bar_sure = bar_sure.min(spacing::sure(&fit));
                            if times > 1 {
                                bar_sure = bar_sure.min(0.4);
                            }
                            places = fit.places;
                        }
                        None => {
                            bar_sure = 0.1;
                            places = spacing::evenly(count, quarters(meter));
                            told.even.push(number);
                        }
                    }
                }
            }
            let bar = Bar::new(number, meter.0, meter.1);
            let ticks = bar.ticks(quarter);
            let tick = |at: &Frac| (*at * Frac::whole(quarter as i64)).round().max(0) as u32;
            let mut ticks_of: Vec<u32> = places.iter().map(tick).collect();
            // (Two at one place would be one: a tick apart they are still two.)
            for n in 1..ticks_of.len() {
                ticks_of[n] = ticks_of[n].max(ticks_of[n - 1] + 1);
            }
            let ends = ticks_of.iter().skip(1).copied().chain([ticks]);
            let own = ticks_of.iter().zip(ends);
            events.push(
                own.map(|(on, end)| (start + on, start + end.max(on + 1)))
                    .collect(),
            );
            sure += bar_sure as f64 * count as f64;
            struck += count;
            drawn.push(DrawnBar {
                bar: number,
                line: measure.line + 1,
                columns: Vec::with_capacity(count),
                sure: bar_sure,
            });
            bars.push(bar);
            start = start.saturating_add(ticks);
            number += 1;
            if start > MOST_TICKS {
                return Err(TextError::one("the bars are too long all together"));
            }
        }
        self.say_lengths(&told, &drawn, &bars);
        let (board, notes) = self.strike(&events, &mut drawn, &bars)?;
        self.say_signs();
        let frame = Frame::new(board, quarter, bars);
        let named = frame.bars.first().zip(frame.bars.last());
        Ok(Reading {
            notes,
            named: named
                .map(|(a, b)| (a.number, b.number))
                .into_iter()
                .collect(),
            frame,
            open_ties: Vec::new(),
            exact: false,
            sure: match struck {
                0 => 1.0,
                _ => (sure / struck as f64) as f32,
            },
            guessed: self.guessed,
            warnings: self.warnings,
            tempo: self.head.tempo,
            title: self.head.title,
            artist: self.head.artist,
            drawn,
        })
    }

    /// The first bar is clearly narrower than the others beside it, or below it.
    fn is_narrow(&self) -> bool {
        let with = |m: &&Measure| !m.columns.is_empty();
        let mut others = self.measures.iter().skip(1).filter(with);
        let beside = |m: &&Measure| m.line == self.measures[0].line;
        let next = others.clone().find(beside).or(others.next());
        next.is_some_and(|n| self.measures[0].width * 10 <= n.width * 7)
    }

    fn say_lengths(&mut self, told: &Told, drawn: &[DrawnBar], bars: &[Bar]) {
        // The metre as the bars have it.
        let with = bars.iter().zip(&self.measures);
        let with = with.filter(|(_, m)| !m.columns.is_empty());
        let mut normal = with.clone().filter(|(b, _)| !told.long.contains(&b.number));
        let bar = normal.clone().nth(1).or(normal.next()).map(|b| b.0);
        if self.head.meters.is_empty() {
            if let Some(bar) = bar {
                let said = format!("It is in {}/{}", bar.beats, bar.unit);
                self.guessed.insert(0, said);
            }
        }
        if !told.wrong.is_empty() {
            self.warnings.push(format!(
                "The lengths that stand over {} do not fit the metre: the spaces were read instead",
                bars_named(&told.wrong)
            ));
        }
        if let Some((beats, unit)) = told.short {
            self.guessed
                .push(format!("It begins with an upbeat of {beats}/{unit}"));
        }
        if !told.long.is_empty() {
            self.guessed.push(match self.lined {
                true => format!(
                    "There are more notes in {} than the metre has room for: it is made longer",
                    bars_named(&told.long)
                ),
                false => {
                    let mut long = with.map(|(b, _)| (b.beats, b.unit));
                    let first = long.next().filter(|first| long.all(|l| l == *first));
                    let of = first.map_or(String::new(), |(b, u)| format!(", of {b}/{u}"));
                    format!("There are no bar lines: each line of the tab is one long bar{of}")
                }
            });
        }
        if !told.even.is_empty() {
            self.guessed.push(format!(
                "The numbers in {} fit no rhythm: all are as long as each other",
                bars_named(&told.even)
            ));
        }
        let with = drawn
            .iter()
            .zip(&self.measures)
            .filter(|(_, m)| !m.columns.is_empty());
        let unsure: Vec<u32> = with
            .clone()
            .filter(|(d, _)| d.sure < 0.45 && !told.even.contains(&d.bar))
            .map(|(d, _)| d.bar)
            .collect();
        if !unsure.is_empty() && unsure.len() * 2 <= with.count() {
            self.guessed.push(format!(
                "The lengths in {} are the least sure",
                bars_named(&unsure)
            ));
        }
    }

    /// Makes the notes. The columns that are struck are given to their bars.
    fn strike(
        &mut self,
        events: &[Vec<(u32, u32)>],
        drawn: &mut [DrawnBar],
        bars: &[Bar],
    ) -> Result<(Fretboard, Vec<TabNote>), TextError> {
        let full = Fretboard::new(self.strung.tuning.clone(), self.capo, MAX_FRET);
        let board = full.map_err(|e| TextError::one(&e))?;
        let mut notes: Vec<TabNote> = Vec::new();
        // The last note of each string, and the bar it is in.
        let mut last: Vec<Option<(usize, usize)>> = vec![None; board.strings() as usize + 1];
        let mut starts: Vec<usize> = Vec::with_capacity(bars.len());
        let (mut ties, mut high) = (0usize, 0usize);
        for (i, (measure, events)) in self.measures.iter().zip(events).enumerate() {
            starts.push(notes.len());
            if measure.same && measure.columns.is_empty() && i > 0 {
                // The notes that begin in the bar before.
                let long = bars[i - 1].ticks(self.frame.quarter);
                let before = notes[starts[i - 1]..].to_vec();
                notes.extend(before.into_iter().map(|n| TabNote {
                    tick: n.tick + long,
                    ..n
                }));
            }
            for (n, (column, (on, end))) in measure.columns.iter().zip(events).enumerate() {
                let short = (self.frame.quarter / 16).max(1);
                let many = column.graces.len() as u32;
                for (k, (letter, hit)) in column.graces.iter().enumerate() {
                    let string = hit.string as usize;
                    let tick = on.checked_sub((many - k as u32) * short);
                    let key = board.pitch(hit.string, hit.fret).filter(|k| *k < 128);
                    let (Some(tick), Some(pitch), Some(before)) = (tick, key, last.get_mut(string))
                    else {
                        continue;
                    };
                    // It takes its time from the note before.
                    if let Some(note) = before.and_then(|b| notes.get_mut(b.0)) {
                        note.len = note.len.min(tick.saturating_sub(note.tick).max(1));
                    }
                    let mut play = hit.play;
                    play.string = hit.string;
                    if before.is_none() {
                        play.reach = Reach::Struck;
                    }
                    *before = Some((notes.len(), i));
                    drawn[i].columns.push(*letter);
                    notes.push(TabNote {
                        tick,
                        len: short,
                        pitch,
                        vel: marks::louder(VELOCITY, play.mark),
                        mute: false,
                        play,
                    });
                }
                let mut struck = false;
                for hit in &column.hits {
                    let Some(before) = last.get_mut(hit.string as usize) else {
                        continue;
                    };
                    // (Programs draw a note that is held over a bar line in brackets again.)
                    let held = before.filter(|b| n == 0 && hit.bracket && b.1 + 1 == i);
                    let held = held.filter(|b| {
                        let plain = hit.play.mark == Mark::Ghost && hit.bend.is_none();
                        plain && board.held(notes[b.0].pitch, &notes[b.0].play) == Some(hit.fret)
                    });
                    if let Some((note, _)) = held {
                        notes[note].len = end - notes[note].tick;
                        *before = Some((note, i));
                        ties += 1;
                        continue;
                    }
                    let mut play = hit.play;
                    play.string = hit.string;
                    if before.is_none() && play.reach != Reach::Struck {
                        play.reach = Reach::Struck;
                    }
                    if let Some((kind, cents)) = hit.bend {
                        self.found.bends += usize::from(cents.is_none());
                        play.bend = Bend::usual(kind, cents.unwrap_or(200), end - on);
                    }
                    let up = match play.harmonic {
                        Harmonic::None => 0,
                        _ => cubed_tracker::native::tab::overtone(play.partial),
                    };
                    let key = board.pitch(hit.string, hit.fret);
                    let key = key.and_then(|k| k.checked_add(up)).filter(|k| *k < 128);
                    let Some(pitch) = key else {
                        high += 1;
                        continue;
                    };
                    *before = Some((notes.len(), i));
                    struck = true;
                    notes.push(TabNote {
                        tick: *on,
                        len: end - on,
                        pitch,
                        vel: marks::louder(VELOCITY, play.mark),
                        mute: false,
                        play,
                    });
                }
                if struck {
                    drawn[i].columns.push(column.letter);
                }
            }
            if notes.len() > MOST_NOTES {
                return Err(TextError::one("a tab has at most 262144 notes"));
            }
        }
        if ties > 0 {
            self.guessed.push(format!(
                "A number in brackets that a bar begins with is held from the bar before ({})",
                times_named(ties)
            ));
        }
        if high > 0 {
            self.warnings.push(format!(
                "{high} notes are higher than any key: they are left out"
            ));
        }
        notes.sort_by_key(|n| (n.tick, n.pitch, n.play.string));
        let held = notes.iter().filter_map(|n| board.held(n.pitch, &n.play));
        let used = held.max().unwrap_or(0).saturating_add(self.capo);
        let frets = used.clamp(24, MAX_FRET);
        let board = Fretboard::new(board.tuning, self.capo, frets);
        Ok((board.map_err(|e| TextError::one(&e))?, notes))
    }

    fn say_signs(&mut self) {
        if self.found.bends > 0 {
            self.guessed.push(format!(
                "A bend that does not say how far is a whole tone ({})",
                times_named(self.found.bends)
            ));
        }
        if self.found.trills > 0 {
            self.guessed.push(format!(
                "A trill that names no second fret is with the one two higher ({})",
                times_named(self.found.trills)
            ));
        }
        let first = self.first_bar();
        for (sign, (count, bar)) in self.found.unknown.iter().take(8) {
            self.warnings.push(format!(
                "The sign '{sign}' is not understood and left out: {}, first in bar {}",
                times_named(*count),
                first + *bar as u32
            ));
        }
        if self.head.again {
            let what = "What is to be played again is not repeated: each bar is there once";
            self.warnings.push(what.to_owned());
        }
        if self.chords {
            self.warnings
                .push("The names of chords are left out".to_owned());
        }
    }
}

/// What is to be said of the bars' lengths.
#[derive(Debug, Default)]
struct Told {
    wrong: Vec<u32>,
    even: Vec<u32>,
    long: Vec<u32>,
    short: Option<(u16, u16)>,
}

fn times_named(count: usize) -> String {
    match count {
        1 => "once".to_owned(),
        n => format!("{n} times"),
    }
}

/// Where the notes of a bar begin by its letters or its count, in quarters.
fn said_places(measure: &Measure, meter: (u16, u16)) -> Option<Vec<Frac>> {
    if measure.columns.is_empty() {
        return None;
    }
    if let Some((places, _)) = &measure.letters {
        return Some(places.clone());
    }
    let count = measure.count.as_ref()?;
    let beat = if meter.1 == 8 {
        Frac::new(1, 2)
    } else {
        Frac::whole(1)
    };
    Some(count.iter().map(|c| *c * beat).collect())
}

/// The metre of a first bar that is much shorter than the others: an upbeat.
fn short_bar(bar: &Columns, meter: (u16, u16), usual: Usual) -> Option<(u16, u16)> {
    let wide = usual.wide.filter(|_| !bar.at.is_empty())?;
    let quarters = bar.width.saturating_sub(usual.lead) as f64 / wide;
    let whole = 4.0 * meter.0 as f64 / meter.1.max(1) as f64;
    let parts = if meter.1 == 8 { 2.0 } else { 1.0 };
    let beats = (quarters * parts).round();
    let fits =
        beats >= 1.0 && beats / parts <= 0.6 * whole && (quarters * parts - beats).abs() < 0.3;
    fits.then_some((beats as u16, meter.1.max(4)))
}

/// How many bars of the metre a drawn one is that has no bar lines in it, or too many notes.
fn times(bar: &Columns, meter: (u16, u16)) -> u16 {
    let quarters = 4.0 * meter.0 as f64 / meter.1.max(1) as f64;
    let least = (bar.at.len() as f64 / (8.0 * quarters)).ceil().max(1.0);
    let mut steps = [0usize; 16];
    for pair in bar.at.windows(2) {
        steps[(pair[1] - pair[0]).min(15)] += 1;
    }
    let step = (1..15).max_by_key(|s| (steps[*s], std::cmp::Reverse(*s)));
    // (Mostly eighths, two or more columns each.)
    let quarter = 2.0 * step.filter(|s| steps[*s] > 0).unwrap_or(2).max(2) as f64;
    let bars = (bar.width as f64 / (quarter * quarters)).round();
    bars.max(least).min(64.0) as u16
}
