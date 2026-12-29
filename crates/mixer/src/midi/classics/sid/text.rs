//! The tables of a voice as a line of text.
//!
//! The wave table is its rows with blanks between them, and a row is a wave, a note, a slide and
//! how long it stands, each of which may be left out:
//!
//! ```text
//! noise@C6  pulse@C3~-512*4  |: pulse+0/4/7 :|
//! ```
//!
//! | | |
//! |---|---|
//! | `tri` `saw` `pulse` `noise` | the waveform. Several together: `tri&pulse`. `none` is silent |
//! | `&sync` `&ring` `&test` | the other bits of the control register |
//! | `(pulse)` | with the gate off: the note dies away, and a row with the gate on strikes it again |
//! | nothing, or `+7` `-12` | the note: the key, or so many semitones over or under it |
//! | `+0/4/7` | a row for each of these, all alike: an arpeggio |
//! | `@C#5` | this note, whatever key is played |
//! | `=` | the note as it stands, with the slides so far. A row without a wave says nothing for it |
//! | `~-512` | added to the frequency register in every frame |
//! | `*4` | it stands four frames, one if nothing is said |
//! | `\|:` and `:\|` | what is between them goes round until the note is over |
//!
//! A table of the pulse width or the cutoff is where it begins, and then where it goes and in how
//! many frames: `768 |: 1792*64 768*64 :|`. `*0` is at once, and the next row begins in the same
//! frame. These are values of the register; a width under 0 or over 4095 comes in again at the
//! other end.

use std::fmt::Write as _;

use serde_json::Value;

/// How a row of the wave table means its note.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Note {
    /// Semitones from the key.
    Key(i32),
    /// 0 is C-0, 48 the middle C.
    Fixed(i32),
    Before,
}

/// A row of the wave table, `wave` as the node has it (0 is the one before).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Step {
    pub wave: u8,
    pub note: Note,
    pub slide: i32,
    pub frames: u32,
}

/// Rows, and the one that comes after the last (from 1; 0: it stays there).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Table<T> {
    pub rows: Vec<T>,
    pub back: usize,
}

/// A table of the pulse width or the cutoff: where it begins, and in each row where it goes and
/// in how many frames.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Sweep {
    pub start: i32,
    pub table: Table<(i32, u32)>,
}

const GATE: u8 = 1;
/// The bits of the control register by name.
const BITS: [(&str, u8); 7] = [
    ("tri", 0x10),
    ("saw", 0x20),
    ("pulse", 0x40),
    ("noise", 0x80),
    ("sync", 2),
    ("ring", 4),
    ("test", 8),
];
/// Of a row that is silent, over the low four bits.
const SILENT: u8 = 0xE0;
const KEYS: [&str; 12] = [
    "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
];
/// The highest note of the chip's table, B-7.
const LAST_NOTE: i32 = 95;

/// A control byte from what a person calls it, `(..)` with the gate off.
pub(super) fn wave(name: &str) -> Result<u8, String> {
    let (names, gate) = match name.strip_prefix('(').and_then(|n| n.strip_suffix(')')) {
        Some(inner) => (inner, 0),
        None => (name, GATE),
    };
    let mut byte = gate;
    for part in names.split('&').filter(|part| *part != "none") {
        let bit = BITS.iter().find(|(name, _)| *name == part);
        byte |= bit.ok_or_else(|| format!("'{part}' is no wave"))?.1;
    }
    Ok(if byte < 0x10 { SILENT | byte } else { byte })
}

/// The other way. What the node has no other word for (0xE0 and up is silence, not four waves)
/// has none here either.
pub(super) fn wave_text(byte: u8) -> String {
    let byte = if byte & 0xF0 == SILENT {
        byte & 0x0F
    } else {
        byte
    };
    let has = BITS.iter().filter(|(_, bit)| byte & bit != 0);
    let mut names: Vec<&str> = has.map(|(name, _)| *name).collect();
    if names.is_empty() {
        names.push("none");
    }
    let names = names.join("&");
    if byte & GATE == 0 {
        format!("({names})")
    } else {
        names
    }
}

fn fixed(name: &str) -> Option<i32> {
    let key = name.trim_end_matches(|c: char| c.is_ascii_digit());
    let octave: i32 = name[key.len()..].parse().ok()?;
    let key = KEYS.iter().position(|k| *k == key)? as i32;
    Some(12 * octave + key).filter(|note| (0..=LAST_NOTE).contains(note))
}

/// Takes the number after a mark off the end of a word.
fn tail<T: std::str::FromStr>(word: &mut &str, mark: char) -> Result<Option<T>, String> {
    let Some((rest, number)) = word.split_once(mark) else {
        return Ok(None);
    };
    let read = number.parse().map_err(|_| format!("'{mark}{number}'?"))?;
    *word = rest;
    Ok(Some(read))
}

/// The rows a word stands for: one, or one for each note of an arpeggio.
fn steps(word: &str) -> Result<Vec<Step>, String> {
    let mut rest = word;
    let frames = tail(&mut rest, '*')?.unwrap_or(1);
    let slide = tail(&mut rest, '~')?.unwrap_or(0);
    let end = rest.find(['+', '-', '@', '=']).unwrap_or(rest.len());
    let (name, note) = rest.split_at(end);
    let wave = if name.is_empty() { 0 } else { wave(name)? };
    let of = |note| Step {
        wave,
        note,
        slide,
        frames,
    };
    let number = |text: &str| text.parse::<i32>().map_err(|_| format!("'{text}'?"));
    Ok(match note.chars().next() {
        None if wave == 0 => vec![of(Note::Before)],
        None => vec![of(Note::Key(0))],
        Some('=') => vec![of(Note::Before)],
        Some('@') => {
            let note = fixed(&note[1..]).ok_or_else(|| format!("'{note}' is no note"))?;
            vec![of(Note::Fixed(note))]
        }
        Some(_) => {
            let notes = note.split('/');
            let notes: Result<Vec<i32>, String> = notes.map(number).collect();
            notes?.into_iter().map(|n| of(Note::Key(n))).collect()
        }
    })
}

/// Words with the marks of what goes round taken out: which row the table goes back to.
fn table<T>(text: &str, read: impl Fn(&str) -> Result<Vec<T>, String>) -> Result<Table<T>, String> {
    let mut rows = Vec::new();
    let mut back = 0;
    let mut words = text.split_whitespace();
    while let Some(word) = words.next() {
        match word {
            "|:" if back == 0 => back = rows.len() + 1,
            ":|" if back > 0 && back <= rows.len() && words.next().is_none() => {
                return Ok(Table { rows, back })
            }
            "|:" | ":|" => {
                return Err(format!(
                    "'{text}': one part goes round, the last, between |: and :|"
                ))
            }
            _ => rows.extend(read(word).map_err(|e| format!("'{word}': {e}"))?),
        }
    }
    if back > 0 {
        return Err(format!("'{text}': |: without :|"));
    }
    Ok(Table { rows, back })
}

fn written<T>(table: &Table<T>, word: impl Fn(&T) -> String) -> String {
    let mut words = Vec::new();
    for (i, row) in table.rows.iter().enumerate() {
        if i + 1 == table.back {
            words.push("|:".to_string());
        }
        words.push(word(row));
    }
    if table.back > 0 {
        words.push(":|".into());
    }
    words.join(" ")
}

pub(super) fn waves(text: &str) -> Result<Table<Step>, String> {
    let table = table(text, steps)?;
    match table.rows.is_empty() {
        true => Err("a wave table has a row".into()),
        false => Ok(table),
    }
}

/// A wave table as [`waves`] reads it.
pub(super) fn waves_text(table: &Table<Step>) -> String {
    written(table, |step| {
        let mut word = match step.wave {
            0 => String::new(),
            wave => wave_text(wave),
        };
        let _ = match step.note {
            Note::Key(0) if step.wave != 0 => Ok(()),
            Note::Key(n) => write!(word, "{n:+}"),
            Note::Fixed(n) => {
                let (octave, key) = (n / 12, KEYS[(n % 12) as usize]);
                write!(word, "@{key}{octave}")
            }
            Note::Before => write!(word, "="),
        };
        if step.slide != 0 {
            let _ = write!(word, "~{}", step.slide);
        }
        if step.frames != 1 {
            let _ = write!(word, "*{}", step.frames);
        }
        word
    })
}

/// A number, or a text of a table.
pub(super) fn sweep(value: &Value) -> Result<Sweep, String> {
    if let Some(start) = value.as_i64() {
        let (rows, back) = (Vec::new(), 0);
        return Ok(Sweep {
            start: start as i32,
            table: Table { rows, back },
        });
    }
    let text = value.as_str().ok_or("a whole number or a table")?;
    let (start, rest) = text.trim().split_once(' ').unwrap_or((text.trim(), ""));
    let number = |text: &str| text.parse::<i32>().map_err(|_| format!("'{text}'?"));
    let row = |word: &str| {
        let mut rest = word;
        let frames = tail(&mut rest, '*')?.unwrap_or(1);
        Ok(vec![(number(rest)?, frames)])
    };
    Ok(Sweep {
        start: number(start)?,
        table: table(rest, row)?,
    })
}

/// A table as [`sweep`] reads it, or the number it is.
pub(super) fn sweep_text(sweep: &Sweep) -> Value {
    if sweep.table.rows.is_empty() {
        return sweep.start.into();
    }
    let rows = written(&sweep.table, |(to, frames)| match frames {
        1 => to.to_string(),
        _ => format!("{to}*{frames}"),
    });
    format!("{} {rows}", sweep.start).into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_wave_table_is_read_as_it_is_written() {
        for text in [
            "pulse",
            "noise@C6 pulse@F#3~-512*4 |: pulse pulse+4 pulse+7 :|",
            "tri&sync&ring-12 (noise)= +7*3 =~48 (none)",
            "|: saw+12*2 = :|",
            "test tri&saw&pulse&noise",
        ] {
            assert_eq!(waves_text(&waves(text).unwrap()), text);
        }
        let chord = waves("saw |: pulse-12/0/7*2 :|").unwrap();
        assert_eq!(
            chord,
            waves("saw |: pulse-12*2 pulse*2 pulse+7*2 :|").unwrap()
        );
        assert_eq!((chord.rows.len(), chord.back), (4, 2));
        assert_eq!(waves("(pulse)=").unwrap().rows[0].wave, 0x40);
        assert_eq!(waves("none&test").unwrap().rows[0].wave, 0xE9);
        assert_eq!(waves("noise@C4").unwrap().rows[0].note, Note::Fixed(48));
    }

    #[test]
    fn a_wrong_table_is_refused() {
        for wrong in [
            "",
            "puls",
            "pulse+x",
            "pulse@H3",
            "pulse@C8",
            "pulse*x",
            "|: saw",
            "saw :|",
            "|: :|",
            "|: saw :| saw",
            "|: saw |: saw :|",
            "pulse~a",
            "(pulse",
            "saw+",
        ] {
            assert!(waves(wrong).is_err(), "{wrong}");
        }
        for wrong in [
            json!("x"),
            json!(1.5),
            json!("7 a*3"),
            json!("7 8*"),
            json!([]),
        ] {
            assert!(sweep(&wrong).is_err(), "{wrong}");
        }
    }

    #[test]
    fn a_sweep_is_read_as_it_is_written() {
        for value in [
            json!(768),
            json!("768 |: 1792*64 768*64 :|"),
            json!("0 -8*0 5"),
        ] {
            assert_eq!(sweep_text(&sweep(&value).unwrap()), value);
        }
    }
}
