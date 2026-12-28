//! What is in the bars of a drawn system: numbers, and the signs between them.

use std::collections::BTreeMap;

use cubed_tracker::native::tab::{
    BendKind, Damp, Mark, Play, Reach, Shake, SlideIn, SlideOut, Strike, MAX_STRINGS,
};

use super::lines::{Line, System};
use crate::harmonic;

/// The columns of a bar that are looked at.
const MOST_COLUMNS: usize = 2048;
/// The columns between a slide's stroke and the numbers it is drawn between.
const NEAR: usize = 3;
/// And those between a number and a stroke that stands right before the next one: from there, and
/// not from nowhere.
const FROM: usize = 5;

/// A number on a string, or an `x`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Hit {
    /// 1: the thinnest string.
    pub string: u8,
    /// Its columns, from the bar's start.
    pub from: usize,
    pub to: usize,
    /// The column of its line.
    pub at: usize,
    pub fret: u8,
    pub play: Play,
    /// A bend and how many cents; none high enough was said.
    pub bend: Option<(BendKind, Option<i16>)>,
    /// It stands in brackets.
    pub bracket: bool,
    /// A sign of its own is right before it: a bracket, or the `t` of a tap.
    pub sign: bool,
}

/// A bar as it is drawn.
#[derive(Clone, Debug, Default)]
pub(super) struct Drawn {
    /// Its column on the first string that has one.
    pub at: usize,
    pub width: usize,
    pub hits: Vec<Hit>,
    /// `%`: as the bar before.
    pub same: bool,
    /// There is a repeat sign at one of its ends.
    pub repeat: bool,
}

/// What was read that is not of one bar.
#[derive(Clone, Debug, Default)]
pub(super) struct Found {
    /// Signs that nobody knows, how often, and the first bar (from 0).
    pub unknown: BTreeMap<char, (usize, usize)>,
    pub bends: usize,
    pub trills: usize,
}

/// The parts of a line between its bar lines.
fn parts(letters: &[char]) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut at = 0;
    for part in letters.split(|c| *c == '|') {
        out.push((at, at + part.len()));
        at += part.len() + 1;
    }
    out
}

/// The bars of a system: for each string its columns.
fn cut(lines: &[Line], system: &System) -> Vec<Vec<(usize, usize)>> {
    let own = |i: usize| {
        let s = &system[i];
        &lines[s.line].letters[..s.end]
    };
    let wide = |part: &(usize, usize)| part.1 - part.0 >= 3;
    // As many on every string: they are the same bars, also where a string has slipped.
    let each: Vec<Vec<(usize, usize)>> = (0..system.len())
        .map(|i| {
            let body = system[i].body;
            let parts = parts(&own(i)[body..]).into_iter();
            parts
                .map(|(a, b)| (a + body, b + body))
                .filter(wide)
                .collect()
        })
        .collect();
    if each.iter().all(|e| e.len() == each[0].len()) {
        let count = each[0].len();
        return (0..count)
            .map(|n| each.iter().map(|e| e[n]).collect())
            .collect();
    }
    // Else a bar line is where most strings have one.
    let from = system.iter().map(|s| s.body).max().unwrap_or(0);
    let long = system.iter().map(|s| s.end).max().unwrap_or(0);
    let is_line = |column: usize| {
        let has = |i: &usize| own(*i).get(column) == Some(&'|');
        (0..system.len()).filter(has).count() * 2 > system.len()
    };
    let mut out = Vec::new();
    let first = system.iter().map(|s| s.body).min().unwrap_or(0);
    let mut start = first;
    for column in first..=long {
        if column == long || is_line(column) {
            if column >= start + 3 && column > from {
                out.push(vec![(start, column); system.len()]);
            }
            start = column + 1;
        }
    }
    out
}

/// A way to the next number.
#[derive(Clone, Copy, Debug)]
struct Link {
    sign: char,
    bar: usize,
    /// Its first and its last column.
    at: usize,
    end: usize,
    /// It goes on over the bar line: the last column is of the next bar.
    over: bool,
}

impl Link {
    fn is_slide(&self) -> bool {
        matches!(self.sign, '/' | '\\' | 's')
    }
}

/// Reads the strings of a tab, bar by bar.
pub(super) struct Reader {
    /// The last number of each string: the bar, and its place there.
    last: [Option<(usize, usize)>; MAX_STRINGS + 1],
    links: [Option<Link>; MAX_STRINGS + 1],
    pub bars: Vec<Drawn>,
    pub found: Found,
    most: u8,
}

impl Reader {
    /// `most`: the highest number that is a fret.
    pub fn new(most: u8) -> Reader {
        Reader {
            last: [None; MAX_STRINGS + 1],
            links: [None; MAX_STRINGS + 1],
            bars: Vec::new(),
            found: Found::default(),
            most,
        }
    }

    /// The bars of a system. `strings`: which string each of its lines is, 1 the thinnest.
    pub fn system(&mut self, lines: &[Line], system: &System, strings: &[u8]) {
        for bar in cut(lines, system) {
            let width = bar.iter().map(|(a, b)| b - a).max().unwrap_or(0);
            self.bars.push(Drawn {
                at: bar.first().map_or(0, |b| b.0),
                width: width.min(MOST_COLUMNS),
                ..Drawn::default()
            });
            for ((line, string), (from, to)) in system.iter().zip(strings).zip(&bar) {
                let letters = &lines[line.line].letters;
                let to = (*to).min(line.end).min(from + MOST_COLUMNS);
                let string = (*string as usize).min(MAX_STRINGS);
                self.string(string, letters.get(*from..to).unwrap_or(&[]), *from);
            }
        }
    }

    fn hit(&mut self, place: Option<(usize, usize)>) -> Option<&mut Hit> {
        let (bar, at) = place?;
        self.bars.get_mut(bar)?.hits.get_mut(at)
    }

    /// The last number of a string in this bar, if it ends right before a column.
    fn before(&self, string: usize, column: usize) -> Option<(usize, usize)> {
        let (bar, at) = self.last[string]?;
        let hit = self.bars.get(bar)?.hits.get(at)?;
        (bar + 1 == self.bars.len() && hit.to == column).then_some((bar, at))
    }

    fn string(&mut self, string: usize, letters: &[char], offset: usize) {
        let bar = self.bars.len() - 1;
        let digit = |i: usize| letters.get(i).is_some_and(char::is_ascii_digit);
        let mut next = Play::default();
        let (mut open, mut prebend) = (None, false);
        let mut i = 0;
        while i < letters.len() {
            let c = letters[i];
            let last = self.before(string, i);
            let link = Link {
                sign: c.to_ascii_lowercase(),
                bar,
                at: i,
                end: i,
                over: false,
            };
            match c {
                '-' | ' ' | '.' | ',' | '\'' | '`' | '+' => {}
                '0'..='9' => {
                    let run = letters[i..].iter().take_while(|c| c.is_ascii_digit());
                    let long = self.number(&letters[i..i + run.count()]);
                    let fret = value(&letters[i..i + long]);
                    let play = std::mem::take(&mut next);
                    let bracket = open.take();
                    i = self.note(string, letters, offset, (i, i + long), fret, play, bracket);
                    if prebend {
                        prebend = false;
                        if let Some(hit) = self.hit(self.last[string]) {
                            // `pb9`: the number is what it is bent to.
                            hit.fret = hit.fret.saturating_sub(2);
                            hit.bend = Some((BendKind::Prebend, Some(200)));
                        }
                    }
                    continue;
                }
                'x' | 'X' => {
                    let mut play = std::mem::take(&mut next);
                    play.damp = Damp::Dead;
                    open = None;
                    self.push(string, offset, (i, i + 1), 0, play, false);
                }
                '(' | '<' | '[' | '{' => open = Some(c),
                ')' | '>' | ']' | '}' => {
                    // `>5`: an accent.
                    if c == '>' && open.is_none() && digit(i + 1) {
                        next.mark = Mark::Accent;
                    }
                    open = None;
                }
                'p' | 'P' if matches!(letters.get(i + 1), Some('b' | 'B')) => {
                    i = self.bend(string, letters, i + 2, true);
                    prebend = self.before(string, i).is_none() && digit(i);
                    continue;
                }
                'b' | 'B' => {
                    i = self.bend(string, letters, i + 1, false);
                    continue;
                }
                '^' if last.is_some() => {
                    i = self.bend(string, letters, i + 1, false);
                    continue;
                }
                '^' if digit(i + 1) => next.mark = Mark::Accent,
                'r' | 'R' => {
                    i = self.release(string, letters, i + 1);
                    continue;
                }
                'h' | 'H' | 'p' | 'P' => self.links[string] = Some(link),
                '/' | '\\' | 's' | 'S' => {
                    // `\/`: the whammy bar down and up.
                    if c == '\\' && letters.get(i + 1) == Some(&'/') {
                        if let Some(hit) = self.hit(last) {
                            hit.bend = Some((BendKind::Dip, Some(100)));
                        }
                        i += 2;
                        continue;
                    }
                    // (`5////9` is one long stroke.)
                    let same = letters[i..].iter().take_while(|d| **d == c).count();
                    let end = i + same - 1;
                    let from = self.links[string].filter(|l| i == 0 && l.bar + 1 == bar);
                    self.links[string] = match from.filter(Link::is_slide) {
                        Some(from) => Some(Link {
                            end,
                            over: true,
                            ..from
                        }),
                        None => {
                            self.let_go(string);
                            Some(Link { end, ..link })
                        }
                    };
                    i = end;
                }
                't' | 'T' if matches!(letters.get(i + 1), Some('r' | 'R')) => {
                    i = self.trill(string, letters, i + 2);
                    continue;
                }
                't' | 'T' if digit(i + 1) => next.strike = Strike::Tap,
                't' | 'T' if last.is_some() => {
                    if let Some(hit) = self.hit(last) {
                        hit.play.strike = Strike::Tap;
                    }
                }
                'g' | 'G' if digit(i + 1) => next.grace = true,
                '~' | '\u{2248}' | 'v' | 'V' | 'w' | 'W' => {
                    // (It may stand a little behind its number.)
                    let near = self.last[string].filter(|l| l.0 == bar);
                    let near = near.filter(|_| c == '~' || last.is_some());
                    match self.hit(near) {
                        Some(hit) if matches!(c, 'w' | 'W' | '\u{2248}') => {
                            hit.play.vibrato = Shake::Wide;
                        }
                        Some(hit) if hit.play.vibrato == Shake::None => {
                            hit.play.vibrato = Shake::Slight;
                        }
                        Some(_) => {}
                        None if c == '~' => {}
                        None => self.strange(c),
                    }
                    let same = letters[i..].iter().take_while(|d| **d == c).count();
                    i += same;
                    continue;
                }
                '*' if last.is_some() => {
                    if let Some(hit) = self.hit(last) {
                        let fret = hit.fret;
                        if harmonic::touch(&mut hit.play, fret as f64) {
                            hit.fret = 0;
                        }
                    }
                }
                '*' | ':' | 'o' | 'O' if i < 3 || i + 3 >= letters.len() => {
                    self.bars[bar].repeat = true;
                }
                '%' => self.bars[bar].same = true,
                '=' | '*' | ':' | '"' | '_' => {}
                // `sl.`
                'l' | 'L' if i > 0 && matches!(letters[i - 1], 's' | 'S') => {}
                c => self.strange(c),
            }
            i += 1;
        }
        // A slide that leads to nothing in its bar, unless it goes on right over the line.
        let open = self.links[string].filter(|l| l.bar == bar && l.end + 3 >= letters.len());
        if open.is_none() {
            self.let_go(string);
        }
    }

    fn strange(&mut self, sign: char) {
        let bar = self.bars.len() - 1;
        if self.found.unknown.len() < 64 || self.found.unknown.contains_key(&sign) {
            let known = self.found.unknown.entry(sign).or_insert((0, bar));
            known.0 += 1;
        }
    }

    /// How many digits are one fret: `12` is, `55` are two.
    fn number(&self, digits: &[char]) -> usize {
        let pair = |d: &[char]| d[0] != '0' && value(d) <= self.most;
        match digits.len() {
            0 | 1 => 1,
            2 => 1 + usize::from(pair(digits)),
            // `101212`, but `333` and `5775`.
            n if n % 2 == 0 && digits.chunks(2).all(|d| pair(d) && value(d) <= 24) => 2,
            _ => 1,
        }
    }

    fn push(
        &mut self,
        string: usize,
        offset: usize,
        (from, to): (usize, usize),
        fret: u8,
        play: Play,
        bracket: bool,
    ) {
        let bar = self.bars.len() - 1;
        self.links[string] = None;
        let hits = &mut self.bars[bar].hits;
        hits.push(Hit {
            string: string as u8,
            from,
            to,
            at: offset + from,
            fret,
            play,
            bend: None,
            bracket,
            sign: false,
        });
        self.last[string] = Some((bar, hits.len() - 1));
    }

    /// A number: what it is, and where the next sign is.
    #[allow(clippy::too_many_arguments)]
    fn note(
        &mut self,
        string: usize,
        letters: &[char],
        offset: usize,
        (from, to): (usize, usize),
        mut fret: u8,
        mut play: Play,
        bracket: Option<char>,
    ) -> usize {
        let bar = self.bars.len() - 1;
        let mut after = to;
        let closed = |sign: char| letters.get(to) == Some(&sign);
        let mut ghost = false;
        match bracket {
            Some('<') if closed('>') => {
                after += 1;
                if harmonic::touch(&mut play, fret as f64) {
                    fret = 0;
                }
            }
            Some('[') if closed(']') => {
                after += 1;
                if matches!(fret, 4 | 5 | 7 | 9 | 12 | 19 | 24)
                    && harmonic::touch(&mut play, fret as f64)
                {
                    fret = 0;
                }
            }
            Some('(') => {
                ghost = true;
                after += usize::from(closed(')'));
            }
            Some('{') => after += usize::from(closed('}')),
            _ => {}
        }
        let before = self.last[string].map(|l| (l.0, self.bars[l.0].hits[l.1]));
        if let Some(link) = self.links[string] {
            let wide = from - usize::from(bracket.is_some());
            // (Over a bar line the columns begin again.)
            let gap = match link.bar == bar || link.over {
                true => wide.saturating_sub(link.end + 1),
                false => wide,
            };
            let there = before.filter(|(b, _)| bar - b < 2);
            let near = there.is_some_and(|(b, hit)| {
                b == link.bar && link.at.saturating_sub(hit.to) <= FROM && gap <= NEAR
            });
            match (link.is_slide(), there) {
                (false, Some(_)) => play.reach = Reach::Hammer,
                (true, _) if near => play.reach = Reach::Slide,
                (true, _) if gap <= 1 && link.bar == bar => {
                    play.slide_in = match link.sign {
                        '\\' => SlideIn::Above,
                        _ => SlideIn::Below,
                    };
                }
                _ => self.let_go(string),
            }
            self.links[string] = None;
            ghost &= play.reach == Reach::Struck;
        }
        if ghost {
            play.mark = Mark::Ghost;
        }
        self.push(string, offset, (from, to), fret, play, bracket == Some('('));
        if let Some(hit) = self.hit(self.last[string]) {
            // (Where the signs behind it are looked for.)
            hit.to = after;
            let tapped = from
                .checked_sub(1)
                .is_some_and(|i| matches!(letters[i], 't' | 'T'));
            hit.sign = bracket.is_some() || tapped;
        }
        after
    }

    /// A slide's stroke that no number came after: out of the note before it.
    fn let_go(&mut self, string: usize) {
        let Some(link) = self.links[string].filter(Link::is_slide) else {
            return;
        };
        self.links[string] = None;
        let last = self.last[string].filter(|l| l.0 == link.bar);
        let right = |h: &&mut Hit| h.to <= link.at && h.to + 1 >= link.at;
        if let Some(hit) = self.hit(last).filter(right) {
            hit.play.slide_out = match link.sign {
                '/' => SlideOut::Up,
                _ => SlideOut::Down,
            };
        }
    }

    /// The slides that are still open where the tab ends.
    pub fn finish(&mut self) {
        (0..self.links.len()).for_each(|string| self.let_go(string));
    }

    /// Behind a `b`: to which fret, or how far. Where it ends.
    fn bend(&mut self, string: usize, letters: &[char], from: usize, pre: bool) -> usize {
        let start = from - if pre { 2 } else { 1 };
        let Some(place) = self.before(string, start) else {
            return from;
        };
        let Some(hit) = self.hit(Some(place)) else {
            return from;
        };
        let fret = hit.fret;
        let (cents, mut end) = height(letters, from, fret);
        let kind = if pre {
            BendKind::Prebend
        } else {
            BendKind::Bend
        };
        hit.bend = Some((kind, cents));
        hit.play.mark = Mark::None;
        hit.to = end;
        // `7b9r7`, `7b9r`, `7br`.
        if matches!(letters.get(end), Some('r' | 'R')) {
            end = self.release(string, letters, end + 1);
        }
        end
    }

    /// Behind an `r`: the string goes back, to the fret that may stand there.
    fn release(&mut self, string: usize, letters: &[char], from: usize) -> usize {
        let bar = self.bars.len() - 1;
        let place = self.last[string].filter(|l| l.0 == bar);
        let near = self.before(string, from - 1).is_some();
        let Some(hit) = self.hit(place) else {
            return from;
        };
        let open = matches!(letters.get(from), Some('(')) as usize;
        let to = digits(letters, from + open);
        let end = from + open + to.map_or(0, |t| t.1);
        let end = end + usize::from(open == 1 && letters.get(end) == Some(&')'));
        match (hit.bend, to) {
            (Some((kind, cents)), _) => {
                let kind = match kind {
                    BendKind::Prebend => BendKind::PrebendRelease,
                    BendKind::Bend => BendKind::Release,
                    other => other,
                };
                hit.bend = Some((kind, cents));
                // (A lower number behind it is where it goes back to; another is a new note.)
                let back = to.is_some_and(|(to, _)| {
                    let top = hit.fret as i32 + cents.map_or(2, |c| c as i32 / 100);
                    (hit.fret as i32..=top).contains(&(to as i32))
                });
                hit.to = if back { end } else { from };
                hit.to
            }
            // `9r7`: struck bent, and let down to the 7.
            (None, Some((to, _))) if near && to < hit.fret && hit.fret - to <= 4 => {
                let cents = (hit.fret - to) as i16 * 100;
                hit.bend = Some((BendKind::PrebendRelease, Some(cents)));
                hit.fret = to;
                hit.to = end;
                end
            }
            _ => from,
        }
    }

    /// Behind a `tr`: `5tr7`, `5tr(7)`, `5tr~~~`.
    fn trill(&mut self, string: usize, letters: &[char], from: usize) -> usize {
        let Some(place) = self.before(string, from - 2) else {
            return from;
        };
        let open = matches!(letters.get(from), Some('(')) as usize;
        let to = digits(letters, from + open);
        let mut end = from;
        let mut trill = 2;
        if let (Some((to, long)), Some(hit)) = (to, self.hit(Some(place))) {
            let step = to as i32 - hit.fret as i32;
            if step != 0 && step.abs() <= 12 {
                trill = step as i8;
                end = from + open + long;
                end += usize::from(letters.get(end) == Some(&')'));
            }
        }
        self.found.trills += usize::from(end == from);
        if let Some(hit) = self.hit(Some(place)) {
            (hit.play.trill, hit.play.trill_ticks) = (trill, 120);
            hit.to = end;
        }
        end
    }
}

/// The number that some digits are; far more than a fret for many.
fn value(digits: &[char]) -> u8 {
    let add = |n: u8, c: &char| {
        let digit = c.to_digit(10).unwrap_or(0) as u8;
        n.saturating_mul(10).saturating_add(digit)
    };
    digits.iter().fold(0, add)
}

/// A number of one or two digits, and how many.
fn digits(letters: &[char], from: usize) -> Option<(u8, usize)> {
    let rest = letters.get(from..)?;
    let count = rest.iter().take_while(|c| c.is_ascii_digit()).count();
    let count = count.min(2);
    (count > 0).then(|| (value(&rest[..count]), count))
}

/// How far a bend goes, which stands behind it, in cents: a fret, `1/2`, `full`, either in
/// brackets or not. And where that ends.
fn height(letters: &[char], from: usize, fret: u8) -> (Option<i16>, usize) {
    let open = matches!(letters.get(from), Some('(')) as usize;
    let at = from + open;
    let close = |end: usize| end + usize::from(open == 1 && letters.get(end) == Some(&')'));
    if let Some((cents, long)) = steps(letters.get(at..).unwrap_or(&[])) {
        return (Some(cents), close(at + long));
    }
    if let Some((to, long)) = digits(letters, at) {
        let up = to as i32 - fret as i32;
        if (1..=7).contains(&up) {
            return (Some(up as i16 * 100), close(at + long));
        }
        // `15b7`: of two digits that go too far the first may be the fret. (`7b91` is none.)
        let first = value(&letters[at..at + 1]) as i32 - fret as i32;
        if long == 2 && (1..=7).contains(&first) {
            return (Some(first as i16 * 100), close(at + 1));
        }
    }
    (None, from)
}

/// `1/2`, `1 1/2`, `full`, `half`: whole tones as over the arrows of a tab book, in cents.
pub(super) fn steps(letters: &[char]) -> Option<(i16, usize)> {
    let word: String = letters.iter().take(5).collect::<String>().to_lowercase();
    for (name, cents) in [
        ("1 1/2", 300),
        ("1.1/2", 300),
        ("full", 200),
        ("half", 100),
        ("1/2", 100),
        ("1/4", 50),
        ("3/4", 150),
        ("3/2", 300),
    ] {
        if word.starts_with(name) {
            return Some((cents, name.len()));
        }
    }
    None
}
