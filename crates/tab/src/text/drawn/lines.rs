//! Finds the strings among the lines of a text.

use super::super::pitch;

/// The longest line that is looked at, in letters.
const MOST_LETTERS: usize = 4096;
/// The strings that a drawn system can have. (Fewer than four only with their names.)
const STRINGS: std::ops::RangeInclusive<usize> = 4..=8;

/// A line as it stands in columns.
#[derive(Clone, Debug, Default)]
pub(super) struct Line {
    pub letters: Vec<char>,
    /// The letter of the text that each column is: tabulators and letters of no width make them
    /// others.
    from: Vec<u32>,
}

impl Line {
    /// Long dashes, drawn bar lines and such become the plain ones.
    pub fn new(text: &str) -> Line {
        let mut line = Line::default();
        for (i, c) in text.chars().enumerate() {
            if line.letters.len() >= MOST_LETTERS {
                break;
            }
            let c = match c {
                '\t' => {
                    let next = (line.letters.len() / 8 + 1) * 8;
                    line.letters.resize(next, ' ');
                    line.from.resize(next, i as u32);
                    continue;
                }
                '\u{ad}'
                | '\u{2010}'..='\u{2015}'
                | '\u{2212}'
                | '\u{2500}'
                | '\u{2501}'
                | '\u{2550}'
                | '\u{fe63}'
                | '\u{ff0d}'
                | '\u{af}' => '-',
                '\u{a6}' | '\u{2223}' | '\u{2016}' | '\u{2502}' | '\u{2503}' | '\u{2551}'
                | '\u{251c}' | '\u{2524}' | '\u{253c}' | '\u{ff5c}' => '|',
                '\u{a0}' | '\u{2000}'..='\u{200a}' | '\u{202f}' | '\u{3000}' => ' ',
                // (Of no width: it takes no column.)
                '\u{200b}'..='\u{200f}' | '\u{feff}' | '\u{300}'..='\u{36f}' => continue,
                '\u{d7}' => 'x',
                '\u{223c}' | '\u{2dc}' | '\u{ff5e}' | '\u{3030}' => '~',
                '\u{266f}' => '#',
                '\u{266d}' => 'b',
                '\u{2044}' => '/',
                c => c,
            };
            line.letters.push(c);
            line.from.push(i as u32);
        }
        // Strings that are drawn with other signs.
        let count = |c| line.letters.iter().filter(|x| **x == c).count();
        if count('-') < 3 {
            if let Some(sign) = ['_', '=', '\u{b7}'].into_iter().find(|c| count(*c) >= 6) {
                line.letters
                    .iter_mut()
                    .filter(|c| **c == sign)
                    .for_each(|c| *c = '-');
            }
        }
        line
    }

    pub fn is_blank(&self) -> bool {
        self.letters.iter().all(|c| c.is_whitespace())
    }

    pub fn text(&self) -> String {
        self.letters.iter().collect()
    }

    /// The letter of the text that is in a column, from 0.
    pub fn letter_of(&self, column: usize) -> usize {
        self.from.get(column).map_or(column, |at| *at as usize)
    }
}

/// The name in front of a string.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Name {
    /// 0-11.
    pub step: u8,
    /// The whole key, where it has its octave.
    pub key: Option<u8>,
}

/// A line that is a string: what is on it is from `body` to `end`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct StringLine {
    /// Its place in the list of lines.
    pub line: usize,
    pub name: Option<Name>,
    pub body: usize,
    pub end: usize,
}

/// Strings that stand together, the first as they are drawn.
pub(super) type System = Vec<StringLine>;

fn name(letters: &[char]) -> Option<(Name, usize)> {
    let text: String = letters.iter().take(4).collect();
    let (step, rest) = pitch::letter(&text)?;
    let octave: String = rest.chars().take_while(char::is_ascii_digit).collect();
    let used = text.chars().count() - rest.chars().count() + octave.len();
    let after = letters.get(used).copied().unwrap_or('-');
    // (`b` alone is the string, and `bb` or `Bb` its flat.)
    let fits = after.is_whitespace() || matches!(after, '|' | '-' | ':' | ']' | ')' | '[' | '(');
    if !fits || octave.len() > 1 {
        return None;
    }
    let key = octave.parse::<i32>().ok().map(|o| step + 12 * (o + 1));
    let name = Name {
        step: step.rem_euclid(12) as u8,
        key: key.and_then(|k| u8::try_from(k).ok()).filter(|k| *k < 128),
    };
    Some((name, used))
}

/// Whether a line is a string.
fn string_line(at: usize, line: &Line) -> Option<StringLine> {
    let letters = &line.letters;
    let start = letters.iter().position(|c| !c.is_whitespace())?;
    let mut body = start;
    let mut own = None;
    if let Some((name, used)) = name(&letters[start..]) {
        body += used;
        while letters
            .get(body)
            .is_some_and(|c| c.is_whitespace() || matches!(c, ':' | ']' | ')'))
        {
            body += 1;
        }
        own = Some(name);
    }
    let first = letters.get(body)?;
    let starts = matches!(first, '|' | '-' | '(' | '<' | '[' | 'x' | 'X') || first.is_ascii_digit();
    if !starts {
        return None;
    }
    // What stands behind the last bar line is no part of it, if it is not drawn on.
    let dashes = |part: &[char]| part.iter().filter(|c| **c == '-').count();
    let mut end = letters.len();
    if let Some(last) = letters
        .iter()
        .rposition(|c| *c == '|')
        .filter(|l| *l > body)
    {
        if dashes(&letters[last..]) < 3 {
            end = last + 1;
        }
    }
    while end > body && letters[end - 1].is_whitespace() {
        end -= 1;
    }
    let on = &letters[body..end];
    let full = on.iter().filter(|c| !c.is_whitespace()).count();
    let drawn = |c: &&char| matches!(c, '-' | '|' | '(' | ')') || c.is_ascii_digit();
    let drawn = on.iter().filter(drawn).count();
    // (A short bar that is full has few dashes, but a name, and lines around it.)
    let framed = own.is_some() && *first == '|' && on.ends_with(&['|']) && on.len() > 2;
    if dashes(on) < if framed { 1 } else { 3 } || drawn * 2 < full || has_words(on) {
        return None;
    }
    Some(StringLine {
        line: at,
        name: own,
        body,
        end,
    })
}

/// Whether there are words between the dashes, and not only the letters of a tab.
fn has_words(letters: &[char]) -> bool {
    let runs = letters.split(|c| !c.is_alphabetic());
    runs.filter(|run| run.len() > 2).any(|run| {
        let word: String = run.iter().collect::<String>().to_lowercase();
        let known = word.chars().all(|c| "hpbrsvxtw".contains(c));
        // (`bfull` is a bend.)
        let bare = word.trim_start_matches(['b', 'p']);
        !known && !matches!(bare, "full" | "half" | "slide" | "ring" | "hold")
    })
}

/// The systems of a text.
pub(super) fn systems(lines: &[Line]) -> Vec<System> {
    let strings: Vec<StringLine> = lines
        .iter()
        .enumerate()
        .filter_map(|(i, line)| string_line(i, line))
        .collect();
    let mut runs: Vec<System> = Vec::new();
    for string in &strings {
        match runs
            .last_mut()
            .filter(|r| r[r.len() - 1].line + 1 == string.line)
        {
            Some(run) => run.push(*string),
            None => runs.push(vec![*string]),
        }
    }
    // Pasted with an empty line after each.
    if runs.iter().all(|r| r.len() == 1) {
        runs.clear();
        for string in &strings {
            let next = |r: &&mut System| {
                let last = r[r.len() - 1].line;
                last + 2 == string.line && lines[last + 1].is_blank()
            };
            match runs.last_mut().filter(next) {
                Some(run) => run.push(*string),
                None => runs.push(vec![*string]),
            }
        }
    }
    let usual = usual_count(&runs);
    let mut out = Vec::new();
    for run in runs {
        part(&run, usual, &mut out);
    }
    out
}

/// The strings that most systems have.
fn usual_count(runs: &[System]) -> usize {
    let mut counts = [0usize; 9];
    for run in runs {
        if STRINGS.contains(&run.len()) {
            counts[run.len()] += 1;
        }
    }
    let most = (0..counts.len()).max_by_key(|n| (counts[*n], *n == 6, *n));
    most.filter(|n| counts[*n] > 0).unwrap_or(6)
}

/// Systems that stand right below each other, and lines that only look like strings.
fn part(run: &[StringLine], usual: usize, out: &mut Vec<System>) {
    let steps: Vec<Option<u8>> = run.iter().map(|s| s.name.map(|n| n.step)).collect();
    let named = steps.iter().flatten().count();
    // The names begin again: `e B G D A E e B G D A E`.
    if named == run.len() {
        for count in STRINGS {
            let parts = steps.chunks(count);
            if run.len() > count
                && run.len().is_multiple_of(count)
                && parts.clone().all(|p| p == &steps[..count])
            {
                out.extend(run.chunks(count).map(<[StringLine]>::to_vec));
                return;
            }
        }
    }
    // A bracket or a line over strings that have names.
    if named >= 3 && named < run.len() {
        let own: Vec<StringLine> = run.iter().filter(|s| s.name.is_some()).copied().collect();
        return part(&own, usual, out);
    }
    match run.len() {
        n if STRINGS.contains(&n) && (n == usual || named == n || n != usual + 1) => {
            out.push(run.to_vec());
        }
        n if n == usual + 1 => out.push(run[1..].to_vec()),
        3 if named == 3 => out.push(run.to_vec()),
        n if n > 8 => {
            let count = [usual, 6, 4, 7, 5, 8].into_iter().find(|c| n % c == 0);
            let count = count.unwrap_or(usual);
            let whole = run.chunks(count).filter(|c| c.len() == count);
            out.extend(whole.map(<[StringLine]>::to_vec));
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn counts(text: &str) -> Vec<usize> {
        let lines: Vec<Line> = text.lines().map(Line::new).collect();
        systems(&lines).iter().map(Vec::len).collect()
    }

    fn system(names: &[&str], on: &str) -> String {
        names.iter().map(|n| format!("{n}{on}\n")).collect()
    }

    #[test]
    fn strings_are_found_among_words() {
        let guitar = ["e|", "B|", "G|", "D|", "A|", "E|"];
        let one = system(&guitar, "--3--5h7--|");
        assert_eq!(counts(&one), [6]);
        assert_eq!(counts(&format!("{one}{one}")), [6, 6]);
        assert_eq!(
            counts(&format!(
                "Riff - twice\n   PM-------|\n{one}la la la\n\n{one}"
            )),
            [6, 6]
        );
        // Without names, with a bracket over them, and pasted with empty lines between.
        let bare = system(&["|"; 6], "--3--5h7--|");
        assert_eq!(counts(&format!("{bare}\n|----3-----|\n{bare}")), [6, 6]);
        assert_eq!(counts(&one.replace('\n', "\n\n")), [6]);
        assert_eq!(counts(&system(&["G|", "D|", "A|", "E|"], "--3--5--")), [4]);
        // Long dashes, and lines drawn with other signs.
        assert_eq!(counts(&one.replace('-', "\u{2014}")), [6]);
        assert_eq!(counts(&one.replace('-', "_")), [6]);
        assert_eq!(counts("a - b\n---------\nwords\n"), [0; 0]);
        assert_eq!(counts(&format!("{one}\n-----------------\nThe end\n")), [6]);
    }

    #[test]
    fn a_column_knows_its_letter() {
        let line = Line::new("e\t|--3");
        assert_eq!(line.letters.len(), 12);
        assert_eq!((line.letter_of(0), line.letter_of(8)), (0, 2));
        assert_eq!(line.letter_of(11), 5);
        let line = Line::new("e|\u{200b}--3");
        assert_eq!((line.letters.len(), line.letter_of(4)), (5, 5));
        assert_eq!(line.letter_of(1), 1);
        assert_eq!(line.letter_of(99), 99);
    }
}
