//! What stands over and under the strings: `PM----`, the letters of lengths, a count
//! (`1 & 2 &`), names of chords; and what a text says of its tuning, its capo and its metre.

use super::super::{pitch, value};
use super::bars::steps;
use super::lines::Line;
use crate::frac::Frac;

/// What a mark over the strings does to the notes under it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Over {
    Palm,
    Ring,
    Natural,
    Pinch,
    Artificial,
    Vibrato,
    Tap,
    Accent,
    /// A hammer-on or pull-off to the next number.
    Hammer,
}

/// A mark, with its first and last column.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Span {
    pub what: Over,
    pub from: usize,
    pub to: usize,
}

/// A count: where each word stands, and its place in the bar in beats.
pub(super) type Count = Vec<(usize, Frac)>;

/// A letter of a length.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Letter {
    pub at: usize,
    /// In quarters.
    pub long: Frac,
    /// In brackets: a rest.
    pub rest: bool,
}

fn is_end(c: Option<&char>) -> bool {
    !c.is_some_and(|c| c.is_alphanumeric())
}

/// The marks of a line.
pub(super) fn spans(line: &Line) -> Vec<Span> {
    const WORDS: [(&str, Over, bool); 14] = [
        ("palm mute", Over::Palm, false),
        ("p.m.", Over::Palm, false),
        ("P.M", Over::Palm, true),
        ("PM", Over::Palm, true),
        ("let ring", Over::Ring, false),
        ("l.r.", Over::Ring, false),
        ("n.h.", Over::Natural, false),
        ("NH", Over::Natural, true),
        ("harm.", Over::Natural, false),
        ("Harm", Over::Natural, true),
        ("p.h.", Over::Pinch, false),
        ("PH", Over::Pinch, true),
        ("a.h.", Over::Artificial, false),
        ("AH", Over::Artificial, true),
    ];
    let letters = &line.letters;
    let mut out = Vec::new();
    // A line of one sign again and again: `T   T`, `>  >`, `h p`.
    let mut signs = letters.iter().filter(|c| !c.is_whitespace()).peekable();
    let alone = |i: usize| {
        let next = |i: Option<usize>| i.and_then(|i| letters.get(i)).is_none_or(|c| *c == ' ');
        next(i.checked_sub(1)) && next(Some(i + 1))
    };
    if signs.peek().is_some() && signs.all(|c| "tT>hHpP".contains(*c)) {
        for (i, c) in letters
            .iter()
            .enumerate()
            .filter(|(i, c)| **c != ' ' && alone(*i))
        {
            let what = match c {
                't' | 'T' => Over::Tap,
                '>' => Over::Accent,
                _ => Over::Hammer,
            };
            out.push(Span {
                what,
                from: i,
                to: i,
            });
        }
        return out;
    }
    let mut i = 0;
    while i < letters.len() {
        if letters[i] == '~' {
            let long = letters[i..].iter().take_while(|c| **c == '~').count();
            out.push(Span {
                what: Over::Vibrato,
                from: i,
                to: i + long - 1,
            });
            i += long;
            continue;
        }
        let begins = letters[i].is_alphabetic() && is_end(i.checked_sub(1).map(|b| &letters[b]));
        let word = WORDS.iter().filter(|_| begins).find(|(word, _, exact)| {
            let count = word.len();
            let same = |(a, b): (&char, char)| match exact {
                true => *a == b,
                false => a.eq_ignore_ascii_case(&b),
            };
            letters.len() >= i + count
                && letters[i..].iter().zip(word.chars()).all(same)
                && is_end(letters.get(i + count))
        });
        let Some((word, what, _)) = word else {
            i += 1;
            continue;
        };
        // The line behind it, as `----|` or ` . . . .`.
        let from = i;
        i += word.len();
        let mut to = i - 1;
        let tail = |c: char| matches!(c, '-' | '_' | '.' | '=' | '~');
        while let Some(c) = letters.get(i) {
            let next = letters.get(i + 1).copied().unwrap_or(' ');
            if tail(*c) {
                to = i;
            } else if *c != ' ' || !tail(next) {
                // (A bracket that closes it.)
                to += usize::from(to >= from + word.len() && matches!(c, '|' | '>' | '\''));
                break;
            }
            i += 1;
        }
        out.push(Span {
            what: *what,
            from,
            to,
        });
    }
    out
}

/// How far bends go that are drawn as arrows: `full`, `1/2`, with their columns.
pub(super) fn heights(line: &Line) -> Vec<(usize, i16)> {
    let letters = &line.letters;
    let mut out = Vec::new();
    let mut i = 0;
    while i < letters.len() {
        let begins = is_end(i.checked_sub(1).map(|b| &letters[b]));
        let found =
            steps(&letters[i..]).filter(|(_, long)| begins && is_end(letters.get(i + long)));
        match found {
            Some((cents, long)) => {
                out.push((i, cents));
                i += long;
            }
            None => i += 1,
        }
    }
    out
}

/// The letters of lengths: `q  e e  h.`, and `(q)` for a rest.
pub(super) fn letters(line: &Line) -> Option<Vec<Letter>> {
    let mut out = Vec::new();
    let mut i = 0;
    let mut rest = false;
    let letters = &line.letters;
    while i < letters.len() {
        let c = letters[i];
        if matches!(c, ' ' | '|' | '-' | '(' | ')') {
            rest = c == '(';
            i += 1;
            continue;
        }
        let word = letters[i..].iter();
        let word: String = word
            .take_while(|c| c.is_alphanumeric() || matches!(c, '.' | '+'))
            .collect();
        if !c.is_alphabetic() || word.contains(['x', 'X', 'y', 'Y']) {
            return None;
        }
        // (`tk` and numbers are of the exact form.)
        let value::Length::Part(long) = value::read(&word.to_ascii_lowercase())? else {
            return None;
        };
        out.push(Letter { at: i, long, rest });
        i += word.chars().count();
    }
    out.iter().any(|l| !l.rest).then_some(out)
}

/// A count: `1 & 2 & 3 e & a`, each with its place in beats.
pub(super) fn count(line: &Line) -> Option<Count> {
    let mut out: Count = Vec::new();
    let mut beat: Option<i64> = None;
    let letters = &line.letters;
    let mut i = 0;
    let mut parted = false;
    while i < letters.len() {
        let rest = &letters[i..];
        let c = rest[0].to_ascii_lowercase();
        let mut long = 1;
        match c {
            ' ' | '|' | '-' | '.' | '(' | ')' => {}
            '0'..='9' => {
                long = rest.iter().take_while(|c| c.is_ascii_digit()).count();
                let number: String = rest[..long].iter().collect();
                let number: i64 = number.parse().ok()?;
                let next = beat.map_or(1, |b| b + 2);
                if number != 1 && number != next || number > 16 {
                    return None;
                }
                beat = Some(number - 1);
                out.push((i, Frac::whole(number - 1)));
            }
            '&' | '+' | 'e' | 'a' | 'n' => {
                let and = c == 'a' && rest.len() > 2 && rest[1] == 'n' && rest[2] == 'd';
                long = if and { 3 } else { 1 };
                let part = match c {
                    'e' => Frac::new(1, 4),
                    'a' if !and => Frac::new(3, 4),
                    _ => Frac::new(1, 2),
                };
                out.push((i, Frac::whole(beat?) + part));
                parted = true;
            }
            _ => return None,
        }
        i += long;
    }
    let whole = out.iter().filter(|(_, at)| at.denominator() == 1).count();
    (whole >= 3 || parted && whole > 0).then_some(out)
}

/// Whether the line has nothing but names of chords.
pub(super) fn is_chords(line: &Line) -> bool {
    let text = line.text();
    let mut words = text.split_whitespace().peekable();
    words.peek().is_some()
        && words.all(|word| {
            let is_key = word.starts_with(|c: char| ('A'..='G').contains(&c));
            let rest = pitch::letter(word).map_or("", |(_, rest)| rest);
            let mut rest = rest.to_ascii_lowercase();
            for part in ["maj", "min", "dim", "aug", "sus", "add", "m"] {
                rest = rest.replace(part, "");
            }
            is_key && rest.chars().all(|c| "0123456789/#b+-()abcdefg".contains(c)) && rest.len() < 6
        })
}

/// Short, and no heading of a part, chords or a sentence.
fn is_title(line: &Line) -> bool {
    const PARTS: [&str; 9] = [
        "intro", "verse", "chorus", "bridge", "solo", "riff", "outro", "bass", "guitar",
    ];
    let text = line.text();
    let text = text.trim();
    let low = text.to_lowercase();
    let words = low.split(|c: char| !c.is_alphanumeric());
    let words: Vec<&str> = words.filter(|w| !w.is_empty()).collect();
    let is_part = |w: &&str| PARTS.contains(w) || w.chars().all(|c| c.is_ascii_digit());
    let of_tabs = |w: &&str| matches!(*w, "tab" | "tabs" | "tabbed" | "tablature");
    let sentence = text.ends_with('.') || text.contains(". ");
    text.chars().count() <= 60
        && (1..=8).contains(&words.len())
        && !sentence
        && !text.starts_with('[')
        && !text.contains(['|', '='])
        && !text.contains("--")
        && !words.iter().all(is_part)
        && !words.iter().any(of_tabs)
        && !is_chords(line)
        && !Head::of(line).says_how()
}

/// What a text says of the whole tab.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Head {
    pub capo: Option<u8>,
    /// The thinnest string first.
    pub tuning: Option<Vec<u8>>,
    /// Semitones that all strings are lower.
    pub down: u8,
    /// Keys without octaves, in the order they are written.
    pub steps: Vec<u8>,
    /// Quarters a minute.
    pub tempo: Option<f64>,
    pub title: String,
    pub artist: String,
    pub bass: bool,
    pub ukulele: bool,
    pub banjo: bool,
    /// Metres, by the line they stand on.
    pub meters: Vec<(usize, (u16, u16))>,
    /// Something is to be played again.
    pub again: bool,
}

/// Numbers in a text, with where they end.
fn numbers(text: &str) -> impl Iterator<Item = (f64, usize)> + '_ {
    let mut at = 0;
    std::iter::from_fn(move || {
        let start = at + text.get(at..)?.find(|c: char| c.is_ascii_digit())?;
        let long = text[start..]
            .find(|c: char| !c.is_ascii_digit())
            .unwrap_or(text.len() - start);
        at = start + long;
        Some((text[start..at].parse().unwrap_or(f64::MAX), at))
    })
}

impl Head {
    /// A line that is no string. `near`: right over or under some.
    pub fn line(&mut self, at: usize, line: &Line) {
        let text = line.text();
        let text = text.trim();
        if text.is_empty() || text.len() > 400 {
            return;
        }
        let low = text.to_lowercase();
        let has = |word: &str| {
            low.match_indices(word).any(|(i, _)| {
                let before = low[..i].chars().next_back();
                let after = low[i + word.len()..].chars().next();
                !before.is_some_and(char::is_alphanumeric)
                    && !after.is_some_and(char::is_alphabetic)
            })
        };
        self.bass |= has("bass");
        self.ukulele |= has("ukulele") || has("uke");
        self.banjo |= has("banjo");
        self.again |= has("repeat") || has("times") || is_times(&low);
        if self.capo.is_none() && has("capo") {
            let rest = &low[low.find("capo").map_or(0, |i| i + 4)..];
            let number = numbers(rest).next().map(|n| n.0);
            let roman = ["i", "ii", "iii", "iv", "v", "vi", "vii", "viii", "ix", "x"];
            let word = |w: &str| roman.iter().position(|r| *r == w).map(|i| i as f64 + 1.0);
            let mut words = rest.split(|c: char| !c.is_alphanumeric());
            let capo = number.or_else(|| words.find_map(word));
            self.capo = capo.filter(|c| *c <= 12.0).map(|c| c as u8);
        }
        self.tuning(&low, text, &has);
        self.tempo(&low, &has);
        let (key, value) = text.split_once(':').unwrap_or(("", ""));
        let to = match key.trim().to_lowercase().as_str() {
            "title" | "song" => Some(&mut self.title),
            "artist" | "band" => Some(&mut self.artist),
            _ => None,
        };
        if let Some(to) = to.filter(|to| to.is_empty()) {
            *to = value.trim().chars().take(120).collect();
        }
        self.meter(at, &low, &has);
    }

    /// The first line of a text is often its name: `A Song by Somebody`, or `A Song` over a line
    /// that says the artist, the tuning or the capo. For when all other lines are read: what they
    /// call by its name counts more.
    pub fn first(&mut self, line: &Line, next: Option<&Line>) {
        const NOT: [&str; 12] = [
            "tab",
            "tabs",
            "tabbed",
            "tabbed out",
            "transcribed",
            "written",
            "made",
            "arranged",
            "words",
            "music",
            "lyrics",
            "submitted",
        ];
        let text = line.text();
        let text = text.trim();
        let is_name = |name: &str| !name.is_empty() && name.len() <= 80 && !name.contains(':');
        if !self.title.is_empty() || !is_name(text) {
            return;
        }
        if let Some(at) = text.to_ascii_lowercase().find(" by ") {
            let (title, artist) = (text[..at].trim(), text[at + 4..].trim());
            let low = title.to_ascii_lowercase();
            if NOT.iter().any(|w| low.ends_with(w)) {
                return;
            }
            if self.artist.is_empty() {
                if is_name(title) && is_name(artist) {
                    (self.title, self.artist) = (title.to_owned(), artist.to_owned());
                }
                return;
            }
        }
        if next.is_some_and(Head::is_of_one) && is_title(line) {
            self.title = text.to_owned();
        }
    }

    /// A line that says something of the whole tab, as those under a title do.
    fn is_of_one(line: &Line) -> bool {
        const KEYS: [&str; 8] = [
            "artist", "band", "album", "tuning", "capo", "tempo", "key", "bpm",
        ];
        let low = line.text().trim().to_lowercase();
        let key = low.split_once(':').map_or("", |(key, _)| key.trim());
        KEYS.contains(&key) || low.starts_with("capo ") || Head::of(line).says_how()
    }

    fn of(line: &Line) -> Head {
        let mut head = Head::default();
        head.line(0, line);
        head
    }

    /// How it is to be tuned or played is said.
    fn says_how(&self) -> bool {
        self.tuning.is_some()
            || !self.steps.is_empty()
            || self.down > 0
            || self.capo.is_some()
            || self.tempo.is_some()
            || !self.meters.is_empty()
    }

    fn tuning(&mut self, low: &str, text: &str, has: &dyn Fn(&str) -> bool) {
        let told = ["tuning", "tuned", "tune", "tunning", "strings"];
        let told = told.iter().any(|w| has(w));
        let step = has("step") || has("steps") || has("semitone") || has("semitones");
        let down = has("down") || has("flat") || has("lower");
        if step && down && self.down == 0 {
            let half = low.contains("1/2") || has("half") || has("semitone") || has("\u{bd}");
            let whole = has("whole") || has("full") || has("one") || has("1");
            self.down = match (half, whole) {
                (true, _) if low.contains("1 1/2") || low.contains("one and a half") => 3,
                (true, _) => 1,
                (false, _) if has("2") || has("two") => 4,
                (false, _) => 2,
            };
            return;
        }
        let words = low.replace(['-', '_', ':', ',', '.', '(', ')'], " ");
        let words = words.split_whitespace().collect::<Vec<_>>().join(" ");
        if self.tuning.is_none() && (told || words.len() < 24) {
            // (The longest name first: `drop d` is not in `drop dadgad`.)
            let named = pitch::TUNINGS.iter().skip(1).filter(|(name, _)| {
                !matches!(*name, "bass" | "ukulele" | "banjo") && has_words(&words, name)
            });
            if let Some((_, tuning)) = named.max_by_key(|(name, _)| name.len()) {
                self.tuning = Some(tuning.to_vec());
                return;
            }
            // `Eb tuning`.
            if told && has("eb") && low.split_whitespace().count() < 6 && !low.contains("ab") {
                self.down = 1;
                return;
            }
        }
        if told && self.steps.is_empty() {
            let after = ["tuning", "tuned", "tune", "tunning", "strings"].iter();
            let after = after.filter_map(|w| low.find(w).map(|i| i + w.len())).max();
            let after = after.filter(|a| text.is_char_boundary(*a) && *a <= text.len());
            let rest = &text[after.unwrap_or(0)..];
            if let Some(steps) = keys(rest) {
                self.steps = steps;
            }
        }
    }

    fn tempo(&mut self, low: &str, has: &dyn Fn(&str) -> bool) {
        if self.tempo.is_some() {
            return;
        }
        let glyph = ['\u{2669}', '\u{266a}', '\u{1d15f}']
            .iter()
            .any(|c| low.contains(*c));
        let told = has("tempo") || has("bpm") || low.contains("bpm") || glyph;
        if told {
            let fits = |n: &f64| (30.0..=400.0).contains(n);
            self.tempo = numbers(low).map(|n| n.0).find(fits);
        }
    }

    fn meter(&mut self, at: usize, low: &str, has: &dyn Fn(&str) -> bool) {
        let told = ["time", "meter", "metre", "signature"]
            .iter()
            .any(|w| has(w));
        for word in low.split(|c: char| c.is_whitespace() || matches!(c, ':' | ',' | '(' | ')')) {
            let Some((beats, unit)) = word.split_once('/') else {
                continue;
            };
            let (Ok(beats), Ok(unit)) = (beats.parse::<u16>(), unit.parse::<u16>()) else {
                continue;
            };
            // (`1/2` is a bend or a step, and `6/8` alone on its line a metre.)
            let is_one = (2..=15).contains(&beats) && matches!(unit, 2 | 4 | 8 | 16);
            if is_one && (told || low.len() < 6) {
                self.meters.push((at, (beats, unit)));
                return;
            }
        }
    }
}

fn has_words(text: &str, words: &str) -> bool {
    text.match_indices(words).any(|(i, _)| {
        let end = i + words.len();
        (i == 0 || text.as_bytes()[i - 1] == b' ')
            && (end == text.len() || text.as_bytes()[end] == b' ')
    })
}

/// `x4`, `(4x)`, alone or between spaces.
pub(super) fn is_times(low: &str) -> bool {
    let words = low.split(|c: char| c.is_whitespace() || matches!(c, '(' | ')' | '|' | '[' | ']'));
    let count = |w: &str| w.parse::<u8>().is_ok_and(|n| (2..=64).contains(&n));
    words.filter(|w| w.len() < 4).any(|w| {
        w.strip_prefix('x')
            .or(w.strip_suffix('x'))
            .is_some_and(count)
    })
}

/// `E A D G B e`, `EADGBE`, `D-A-D-G-B-E`: 4 to 8 keys and nothing else before the next words.
fn keys(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut rest = text.trim_start_matches(|c: char| !c.is_alphanumeric());
    while let Some((step, after)) = pitch::letter(rest) {
        out.push(step.rem_euclid(12) as u8);
        let after = after.trim_start_matches(|c: char| c.is_ascii_digit());
        rest = after.trim_start_matches([' ', '-', ',', '/', '|']);
        // (The next word is none of them: `E A D G B E and a capo`.)
        let word: String = rest.chars().take_while(|c| c.is_alphabetic()).collect();
        if word.chars().any(|c| !"ABCDEFGabcdefg".contains(c)) {
            break;
        }
    }
    (4..=8).contains(&out.len()).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn head(text: &str) -> Head {
        let mut head = Head::default();
        for (i, line) in text.lines().enumerate() {
            head.line(i, &Line::new(line));
        }
        head
    }

    #[test]
    fn a_head_says_how_it_is_tuned() {
        let h = head("Song: The Test\nArtist: Nobody\nCapo: 3rd fret\nTempo: 96 bpm, 6/8 time");
        assert_eq!(
            (h.title.as_str(), h.artist.as_str()),
            ("The Test", "Nobody")
        );
        assert_eq!((h.capo, h.tempo), (Some(3), Some(96.0)));
        let first = |text: &str| {
            let lines: Vec<Line> = text.lines().map(Line::new).collect();
            let mut of = head(text);
            of.first(&lines[0], lines.get(1));
            (of.title, of.artist)
        };
        let names = |a: &str, b: &str| (a.to_owned(), b.to_owned());
        let small = "  Small Riff by Nobody ";
        assert_eq!(first(small), names("Small Riff", "Nobody"));
        assert_eq!(first("Tabbed by Nobody"), names("", ""));
        // A line alone is a title over others that say what it is of.
        assert_eq!(first("River Road\nCapo 2nd fret"), names("River Road", ""));
        assert_eq!(first("Help!\nTuning: Standard"), names("Help!", ""));
        let both = "Stood by a River\nArtist: Nobody";
        assert_eq!(first(both), names("Stood by a River", "Nobody"));
        let told = "River Road\nTitle: The Other\nArtist: Nobody";
        assert_eq!(first(told), names("The Other", "Nobody"));
        for not in [
            "[Intro]",
            "Verse 2",
            "Am  F  C  G",
            "This is my first one. Enjoy",
            "Play it slowly.",
            "Bass tab",
            "Drop D tuning",
            "Tabbed by Nobody",
            "==========",
            "one two three four five six seven eight nine",
        ] {
            assert_eq!(first(&format!("{not}\nCapo 2")).0, "", "{not}");
        }
        assert_eq!(first("River Road\nsome words"), names("", ""));
        assert_eq!(h.meters, [(3, (6, 8))]);
        assert_eq!(head("Capo II").capo, Some(2));
        assert_eq!(head("no capo").capo, None);
        assert_eq!(head("Drop D tuning").tuning.unwrap()[5], 38);
        assert_eq!(head("Tuning: DADGAD").tuning.unwrap()[4], 45);
        assert_eq!(head("Tuning: Standard"), Head::default());
        assert_eq!(head("tune down 1/2 step").down, 1);
        assert_eq!(head("Guitars tuned down a half-step").down, 1);
        assert_eq!(head("one whole step down").down, 2);
        assert_eq!(head("Tuning: E A D G B e").steps, [4, 9, 2, 7, 11, 4]);
        assert_eq!(head("Tuning: Eb Ab Db Gb Bb Eb").steps, [3, 8, 1, 6, 10, 3]);
        assert_eq!(head("tuned CGCFAD, two guitars").steps, [0, 7, 0, 5, 9, 2]);
        // Words that only sound like it.
        assert!(head("I love this tune because of the band")
            .steps
            .is_empty());
        assert_eq!(head("bend it 1/2 step up"), Head::default());
        assert!(head("play this x4").again);
    }

    #[test]
    fn what_is_over_the_strings_is_understood() {
        let line = Line::new;
        let palm = spans(&line("   PM-----|   P.M. . . .  let ring---"));
        let of: Vec<_> = palm.iter().map(|s| (s.what, s.from, s.to)).collect();
        assert_eq!(
            of,
            [
                (Over::Palm, 3, 10),
                (Over::Palm, 14, 23),
                (Over::Ring, 26, 36)
            ]
        );
        assert!(spans(&line("the pm spoke, ah")).is_empty());
        assert_eq!(spans(&line("  T   T")).len(), 2);
        assert_eq!(heights(&line("  full  1/2")), [(2, 200), (8, 100)]);
        let said = letters(&line("  q  e(e) h.")).unwrap();
        let at: Vec<(usize, bool)> = said.iter().map(|s| (s.at, s.rest)).collect();
        assert_eq!(at, [(2, false), (5, false), (7, true), (10, false)]);
        assert_eq!(said[3].long, Frac::whole(3));
        assert_eq!(letters(&line("  Em   G")), None);
        assert_eq!(letters(&line("she went west")), None);
        let said = count(&line("1 & 2 & 3 e & a 4")).unwrap();
        assert_eq!((said.len(), said[7].1), (9, Frac::new(11, 4)));
        assert_eq!(count(&line("1 & 2 & | 1 & 2 and")).unwrap().len(), 8);
        for not in ["1 3 4 2", "x02210", "a e", "2 & 3"] {
            assert_eq!(count(&line(not)), None, "{not}");
        }
        assert!(is_chords(&line("  Am7   G/B  F#m  Dsus4 Bb")));
        assert!(!is_chords(&line("A day in the")));
    }
}
