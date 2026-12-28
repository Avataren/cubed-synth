//! The lengths of notes as text: `q`, `e.`, `s3`, `h+e`, `117tk`.

use crate::frac::Frac;

/// The letters, with their length in quarter notes.
const LETTERS: [(char, i64, i64); 8] = [
    ('w', 4, 1),
    ('h', 2, 1),
    ('q', 1, 1),
    ('e', 1, 2),
    ('s', 1, 4),
    ('t', 1, 8),
    ('x', 1, 16),
    ('y', 1, 32),
];

/// How many notes are played in the time of how many.
const TUPLETS: [(u32, i64); 8] = [
    (3, 2),
    (5, 4),
    (6, 4),
    (7, 4),
    (9, 8),
    (10, 8),
    (11, 8),
    (13, 8),
];

/// A length that is read.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Length {
    /// Of a quarter note.
    Part(Frac),
    /// Counted from the tick it starts on.
    Ticks(u32),
}

impl Length {
    /// Where something of this length ends that starts at a place, both in ticks.
    pub fn after(self, place: Frac, quarter: u32) -> Frac {
        match self {
            Length::Part(part) => place + part * Frac::whole(quarter as i64),
            Length::Ticks(ticks) => Frac::whole(place.round() + ticks as i64),
        }
    }
}

/// A length with a name.
pub(super) struct Named {
    pub text: String,
    pub part: Frac,
}

/// All single lengths, the simplest first.
pub(super) fn named() -> &'static [Named] {
    static ALL: std::sync::OnceLock<Vec<Named>> = std::sync::OnceLock::new();
    ALL.get_or_init(|| {
        let mut all: Vec<(u32, Named)> = Vec::new();
        for (i, (letter, n, d)) in LETTERS.iter().enumerate() {
            let small = if i > 5 { 3 } else { 0 };
            let part = Frac::new(*n, *d);
            for (dots, (times, over)) in [(1, 1), (3, 2), (7, 4)].into_iter().enumerate() {
                let text = format!("{letter}{}", ".".repeat(dots));
                let part = part * Frac::new(times, over);
                all.push((small + 2 * dots as u32, Named { text, part }));
            }
            for (i, (count, time)) in TUPLETS.into_iter().enumerate() {
                // (Nobody writes seven whole notes in the time of four.)
                if count > 3 && *n > 1 {
                    continue;
                }
                let part = part * Frac::new(time, count as i64);
                let cost = small + if count == 3 { 3 } else { 6 + i as u32 };
                let text = format!("{letter}{count}");
                all.push((cost, Named { text, part }));
                if count == 3 {
                    let part = part * Frac::new(3, 2);
                    let text = format!("{letter}3.");
                    all.push((cost + 9, Named { text, part }));
                }
            }
        }
        all.sort_by_key(|x| x.0);
        // (`s6` and `s3` are one length: the first is its name.)
        let mut out: Vec<Named> = Vec::new();
        for (_, one) in all {
            if out.iter().all(|x| x.part != one.part) {
                out.push(one);
            }
        }
        out
    })
}

/// The name of a step from a place to a tick, if one letter says it. `last`: the name of the
/// step before, which is taken again if it fits.
pub(super) fn step(place: Frac, to: u32, quarter: u32, last: &str) -> Option<&'static Named> {
    let fits = |x: &&Named| Length::Part(x.part).after(place, quarter).round() == to as i64;
    let all = named();
    all.iter()
        .find(|x| x.text == last)
        .filter(fits)
        .or_else(|| all.iter().find(fits))
}

/// The name of a step from a place to a tick, whatever it is, and the place after it.
pub(super) fn any_step(place: Frac, to: u32, quarter: u32, last: &str) -> (String, Frac) {
    if let Some(one) = step(place, to, quarter, last) {
        return (
            one.text.clone(),
            Length::Part(one.part).after(place, quarter),
        );
    }
    // Two or three without tuplets, the longest first.
    let mut names: Vec<&str> = Vec::new();
    let mut at = place;
    while names.len() < 3 {
        let long = named()
            .iter()
            .filter(|x| !x.text.contains(|c: char| c.is_ascii_digit()) && !x.text.contains(".."))
            .filter(|x| Length::Part(x.part).after(at, quarter).round() <= to as i64)
            .max_by_key(|x| x.part);
        let Some(long) = long else { break };
        names.push(&long.text);
        at = Length::Part(long.part).after(at, quarter);
        if at.round() == to as i64 {
            return (names.join("+"), at);
        }
    }
    let ticks = (to as i64 - place.round()).max(0);
    (format!("{ticks}tk"), Frac::whole(place.round() + ticks))
}

/// Reads a length. None: it is none.
pub(super) fn read(text: &str) -> Option<Length> {
    if let Some(ticks) = text.strip_suffix("tk") {
        return ticks
            .parse()
            .ok()
            .filter(|n| *n < 1 << 24)
            .map(Length::Ticks);
    }
    let mut sum = Frac::ZERO;
    for part in text.split('+') {
        sum = sum + read_one(part)?;
    }
    Some(Length::Part(sum))
}

/// `e`, `e.`, `e3`, `8`, `8.`, `8t`, `1/8`.
fn read_one(text: &str) -> Option<Frac> {
    let text = text.strip_prefix("1/").unwrap_or(text);
    let digits = text.bytes().take_while(u8::is_ascii_digit).count();
    let (part, mut rest) = if digits > 0 {
        // As others write them: the number of the note.
        let number: i64 = text[..digits].parse().ok()?;
        if ![1, 2, 4, 8, 16, 32, 64, 128].contains(&number) {
            return None;
        }
        (Frac::new(4, number), &text[digits..])
    } else {
        let letter = text.chars().next()?;
        let low = letter.to_ascii_lowercase();
        let (_, n, d) = LETTERS.iter().find(|x| x.0 == low)?;
        (Frac::new(*n, *d), &text[letter.len_utf8()..])
    };
    let (mut dots, mut part, mut tuplet) = (0, part, false);
    while !rest.is_empty() {
        if let Some(after) = rest.strip_prefix('.') {
            dots += 1;
            rest = after;
            continue;
        }
        if tuplet {
            return None;
        }
        let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
        let (count, after) = match digits {
            0 => (3, rest.strip_prefix('t')?),
            _ => (rest[..digits].parse().ok()?, &rest[digits..]),
        };
        let (count, time) = TUPLETS.into_iter().find(|x| x.0 == count)?;
        part = part * Frac::new(time, count as i64);
        tuplet = true;
        rest = after;
    }
    part = part
        * match dots {
            0 => Frac::whole(1),
            1 => Frac::new(3, 2),
            2 => Frac::new(7, 4),
            _ => return None,
        };
    Some(part)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_is_read_as_what_it_names() {
        for one in named() {
            assert_eq!(
                read(&one.text),
                Some(Length::Part(one.part)),
                "{}",
                one.text
            );
        }
        let part = |text: &str| match read(text) {
            Some(Length::Part(part)) => Some((part.numerator(), part.denominator())),
            _ => None,
        };
        assert_eq!(part("q"), Some((1, 1)));
        assert_eq!(part("E."), Some((3, 4)));
        assert_eq!(part("8"), part("e"));
        assert_eq!(part("1/16"), part("s"));
        assert_eq!(part("8t"), part("e3"));
        assert_eq!(part("e.3"), part("e3."));
        assert_eq!(part("h+e"), Some((5, 2)));
        assert_eq!(read("117tk"), Some(Length::Ticks(117)));
        for wrong in ["", "z", "3", "e4", "q...", "+", "e+", "tk", "-3tk", "e33"] {
            assert_eq!(read(wrong), None, "{wrong}");
        }
    }

    #[test]
    fn every_step_has_a_name() {
        let mut place = Frac::ZERO;
        for i in 1..=7 {
            let to = Frac::new(960 * i, 7).round() as u32;
            let (name, next) = any_step(place, to, 960, "");
            assert_eq!(name, "s7");
            place = next;
        }
        assert_eq!(place, Frac::whole(960));
        for (to, name) in [
            (960, "q"),
            (1200, "q+s"),
            (640, "q3"),
            (2640, "h+e."),
            (301, "301tk"),
        ] {
            let (text, next) = any_step(Frac::ZERO, to, 960, "");
            assert_eq!((text.as_str(), next.round()), (name, to as i64));
        }
    }
}
