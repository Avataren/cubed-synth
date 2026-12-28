//! Which strings the lines of a system are.

use super::around::Head;
use super::lines::{Name, System};
use crate::text::pitch::TUNINGS;
use cubed_tracker::native::tab::Fretboard;

/// How the tab is strung, and how that is known.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Strung {
    /// The thinnest string first.
    pub tuning: Vec<u8>,
    /// Nothing in the text says it.
    pub guessed: bool,
    /// The thickest string is drawn at the top.
    turned: bool,
}

fn named(name: &str) -> &'static [u8] {
    let found = TUNINGS.iter().find(|t| t.0 == name);
    found.map_or(&[64, 59, 55, 50, 45, 40], |t| t.1)
}

/// The semitones from a key to the nearest of a step: down to a fourth lower, as strings are
/// rather tuned down.
fn off(key: u8, step: u8) -> i32 {
    let up = (step as i32 - key as i32).rem_euclid(12);
    if up > 4 {
        up - 12
    } else {
        up
    }
}

/// The keys of some steps near those of a tuning, and how far they are all together.
fn near(steps: &[Name], base: &[u8]) -> (Vec<u8>, i32) {
    let mut far = 0;
    let keys = steps.iter().zip(base).map(|(name, base)| {
        let by = off(*base, name.step);
        far += by.abs();
        let key = (*base as i32 + by).clamp(0, 127) as u8;
        name.key.unwrap_or(key)
    });
    (keys.collect(), far)
}

/// The strings of the most complete system, by their names.
fn by_names(names: &[Name], head: &Head) -> (Vec<u8>, bool) {
    let mut turned: Vec<Name> = names.to_vec();
    turned.reverse();
    let mut best: Option<(i32, Vec<u8>, bool)> = None;
    let mut offer = |far: i32, keys: Vec<u8>, over: bool| {
        if best.as_ref().is_none_or(|b| far < b.0) {
            best = Some((far, keys, over));
        }
    };
    for (steps, over) in [(names, false), (&turned[..], true)] {
        for (name, base) in TUNINGS {
            let usual = matches!(
                *name,
                "standard"
                    | "7 strings"
                    | "8 strings"
                    | "bass"
                    | "bass 5"
                    | "bass 6"
                    | "ukulele"
                    | "banjo"
            );
            if !usual || base.len() != steps.len() {
                continue;
            }
            let (keys, far) = near(steps, base);
            // (What the text is said to be for.)
            let wanted = match *name {
                "bass" | "bass 5" | "bass 6" => head.bass,
                "ukulele" => head.ukulele,
                "banjo" => head.banjo,
                _ => !head.bass,
            };
            let far = 4 * far + i32::from(over) + if wanted { 0 } else { 2 };
            offer(far, keys, over);
        }
        // Some strings of a guitar, the others left out.
        let guitar = named("standard");
        if steps.len() < guitar.len() {
            for from in 0..=guitar.len() - steps.len() {
                let (_, far) = near(steps, &guitar[from..]);
                if far == 0 {
                    offer(3 + i32::from(over), guitar.to_vec(), over);
                }
            }
        }
    }
    match best {
        Some((_, keys, over)) => (keys, over),
        None => (named("standard").to_vec(), false),
    }
}

/// How a tab is strung.
pub(super) fn strung(systems: &[System], head: &Head, frame: &Fretboard) -> Strung {
    let names = |s: &System| -> Option<Vec<Name>> { s.iter().map(|l| l.name).collect() };
    let most = systems.iter().map(Vec::len).max().unwrap_or(6);
    let told = systems.iter().filter(|s| s.len() == most).find_map(names);
    let (mut tuning, turned) = match &told {
        Some(names) => by_names(names, head),
        None => {
            let base = match most {
                4 if head.ukulele => named("ukulele"),
                4 => named("bass"),
                5 if head.banjo => named("banjo"),
                5 => named("bass 5"),
                6 if head.bass => named("bass 6"),
                6 => named("standard"),
                7 => named("7 strings"),
                8 => named("8 strings"),
                _ => named("standard"),
            };
            // (The track it is read for, if it can be that one.)
            let own = frame.strings() as usize == most && *frame != Fretboard::default();
            let base = if own { &frame.tuning[..] } else { base };
            (base.to_vec(), false)
        }
    };
    let mut guessed = told.is_none();
    // Names that are the usual ones say less than the head of the text.
    let usual = tuning == named("standard") || tuning == named("bass") || guessed;
    if usual {
        if let Some(own) = head.tuning.as_ref().filter(|t| t.len() == tuning.len()) {
            (tuning, guessed) = (own.clone(), false);
        } else if head.steps.len() == tuning.len() {
            let steps = |s: &u8| Name {
                step: *s,
                key: None,
            };
            let down: Vec<Name> = head.steps.iter().map(steps).collect();
            let up: Vec<Name> = down.iter().rev().copied().collect();
            // Mostly said from the thickest string on.
            let (a, b) = (near(&up, &tuning), near(&down, &tuning));
            tuning = if b.1 < a.1 { b.0 } else { a.0 };
            guessed = false;
        } else if head.down > 0 {
            for key in &mut tuning {
                *key = key.saturating_sub(head.down);
            }
            guessed = false;
        }
    }
    Strung {
        tuning,
        guessed,
        turned,
    }
}

/// The systems whose strings have other names than those of the first: which, and how they are
/// tuned, from the thickest string on as people say it. With them the tuning of the first.
pub(super) fn retuned(systems: &[System]) -> Option<(String, Vec<(usize, String)>)> {
    const NAMES: [&str; 12] = [
        "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "Bb", "B",
    ];
    let steps = |s: &System| -> Option<Vec<u8>> {
        let names = s.iter().map(|l| l.name.map(|n| n.step));
        names.collect()
    };
    let most = systems.iter().map(Vec::len).max()?;
    let mut full = systems.iter().filter(|s| s.len() == most);
    let first = full.find_map(steps)?;
    let said = |steps: &[u8]| {
        let names = steps.iter().rev().map(|s| NAMES[*s as usize % 12]);
        names.collect::<Vec<_>>().join(" ")
    };
    let turned: Vec<u8> = first.iter().rev().copied().collect();
    let other = systems.iter().enumerate().filter_map(|(i, system)| {
        let own = steps(system).filter(|s| s.len() == most && *s != first && *s != turned)?;
        Some((i, said(&own)))
    });
    let other: Vec<(usize, String)> = other.take(64).collect();
    (!other.is_empty()).then(|| (said(&first), other))
}

impl Strung {
    /// The string that each line of a system is, 1 the thinnest.
    pub fn strings(&self, system: &System) -> Vec<u8> {
        let count = self.tuning.len();
        let line = |i: usize| match self.turned {
            true => system.len() - 1 - i,
            false => i,
        };
        let first = match system.len() < count {
            // A part of the strings: where their names fit.
            true => (0..=count - system.len())
                .find(|from| {
                    system.iter().enumerate().all(|(i, s)| {
                        let key = self.tuning[from + line(i)];
                        s.name.is_some_and(|n| n.step == key % 12)
                    })
                })
                .unwrap_or(0),
            false => 0,
        };
        (0..system.len())
            .map(|i| (first + line(i)).min(count - 1) as u8 + 1)
            .collect()
    }

    /// `a guitar in standard tuning`, for a guess.
    pub fn called(&self) -> &'static str {
        match &self.tuning[..] {
            t if t == named("bass") => "a bass in standard tuning",
            t if t == named("bass 5") => "a bass with five strings",
            t if t == named("bass 6") => "a bass with six strings",
            t if t == named("ukulele") => "a ukulele",
            t if t == named("banjo") => "a banjo in open G",
            t if t == named("7 strings") => "a guitar with seven strings",
            t if t == named("8 strings") => "a guitar with eight strings",
            t if t == named("standard") => "a guitar in standard tuning",
            _ => "the track",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::lines::{systems, Line};
    use super::*;

    fn read(text: &str) -> (Vec<u8>, Vec<u8>, bool) {
        let lines: Vec<Line> = text.lines().map(Line::new).collect();
        let mut head = Head::default();
        head.line(0, &lines[0]);
        let systems = systems(&lines);
        let strung = strung(&systems, &head, &Fretboard::default());
        let strings = strung.strings(&systems[systems.len() - 1]);
        (strung.tuning, strings, strung.guessed)
    }

    fn drawn(head: &str, names: &str) -> String {
        let lines = names.split(' ').map(|n| format!("\n{n}|--3--5--|"));
        format!("{head}{}", lines.collect::<String>())
    }

    #[test]
    fn strings_are_known_by_their_names() {
        let standard = vec![64, 59, 55, 50, 45, 40];
        let all = vec![1, 2, 3, 4, 5, 6];
        assert_eq!(
            read(&drawn("", "e B G D A E")),
            (standard.clone(), all.clone(), false)
        );
        // The thickest at the top.
        let turned = read(&drawn("", "E A D G B e"));
        assert_eq!(turned, (standard.clone(), vec![6, 5, 4, 3, 2, 1], false));
        assert_eq!(read(&drawn("", "D A F C G D")).0, [62, 57, 53, 48, 43, 38]);
        assert_eq!(read(&drawn("", "E4 B3 G3 D3 A2 D2")).0[5], 38);
        assert_eq!(read(&drawn("", "G D A E")).0, [43, 38, 33, 28]);
        assert_eq!(read(&drawn("", "A E C G")).0, [69, 64, 60, 67]);
        assert_eq!(
            read(&drawn("", "e B G D")),
            (standard.clone(), vec![1, 2, 3, 4], false)
        );
        assert_eq!(read(&drawn("", "D A E")).1, [4, 5, 6]);
        // Not all of them on a second system.
        let second = format!("{}\n{}", drawn("", "e B G D A E"), drawn("", "G D A"));
        assert_eq!(read(&second).1, [3, 4, 5]);
    }

    #[test]
    fn the_head_says_what_names_do_not() {
        let bare = |head: &str, n: usize| {
            let lines = "\n|--3--5--|".repeat(n);
            read(&format!("{head}{lines}"))
        };
        assert_eq!(bare("", 6).0, [64, 59, 55, 50, 45, 40]);
        assert!(bare("", 6).2);
        assert_eq!(bare("", 4).0, [43, 38, 33, 28]);
        assert_eq!(
            bare("Tuning: D A D G A D", 6),
            (vec![62, 57, 55, 50, 45, 38], vec![1, 2, 3, 4, 5, 6], false)
        );
        assert_eq!(bare("tune down half a step", 4).0, [42, 37, 32, 27]);
        let named = read(&drawn("Tuning: Eb Ab Db Gb Bb Eb", "e B G D A E"));
        assert_eq!(named.0, [63, 58, 54, 49, 44, 39]);
    }
}
