//! A tab as text.
//!
//! The **exact** form is a list of beats, bar by bar: a length and the notes that begin
//! together. It says everything of a note, so the same notes come back, and it is meant to be
//! written by hand too, by a language model above all: nothing in it stands in columns that have
//! to be counted. `FORMAT.md` has its grammar and examples.

mod draw;
mod drawn;
mod marks;
mod pitch;
mod read;
mod value;
mod write;

use std::fmt;

pub use draw::Drawing;
pub use pitch::{key_name, TUNINGS};

use crate::stretch::{Frame, TabNote};

/// What was read of a text.
#[derive(Clone, Debug, PartialEq)]
pub struct Reading {
    /// By tick, then pitch.
    pub notes: Vec<TabNote>,
    /// The strings and bars the text has; what it does not say is as it was asked with.
    pub frame: Frame,
    /// The bars that the text itself names, from and to, in order: the ones to write over. The
    /// frame has the empty ones between them too.
    pub named: Vec<(u32, u32)>,
    /// The notes with a `tie` and nothing before them to go on with: they are struck here. In a
    /// song the note before may be in a bar that the text does not have.
    pub open_ties: Vec<OpenTie>,
    /// It was the exact form: nothing is guessed.
    pub exact: bool,
    /// How sure the lengths are, 0-1.
    pub sure: f32,
    /// What was guessed, in words.
    pub guessed: Vec<String>,
    /// What is odd in the text and was read all the same.
    pub warnings: Vec<String>,
    /// What the text says of itself: quarter notes a minute, and names.
    pub tempo: Option<f64>,
    pub title: String,
    pub artist: String,
    /// Where the bars of a drawn tab stand in it: one for each of the frame's.
    pub drawn: Vec<DrawnBar>,
}

/// A bar of a tab that is drawn.
#[derive(Clone, Debug, PartialEq)]
pub struct DrawnBar {
    pub bar: u32,
    /// The line of its first string, from 1.
    pub line: usize,
    /// Where its notes stand on the line, in letters from 0: one for each beat with notes in the
    /// exact text.
    pub columns: Vec<usize>,
    /// How sure its lengths are, 0-1.
    pub sure: f32,
}

/// A note that was to go on with the one before it on its string, which the text does not have.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OpenTie {
    /// Its place in [`Reading::notes`].
    pub note: usize,
    pub bar: u32,
    /// 0: it has none, and goes on with its key.
    pub string: u8,
}

/// A mistake in a text.
#[derive(Clone, Debug, PartialEq)]
pub struct Mistake {
    pub bar: Option<u32>,
    /// From 1.
    pub line: usize,
    pub text: String,
}

impl fmt::Display for Mistake {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match (self.bar, self.line) {
            (Some(bar), line) => write!(f, "bar {bar} (line {line}): {}", self.text),
            (None, 0) => f.write_str(&self.text),
            (None, line) => write!(f, "line {line}: {}", self.text),
        }
    }
}

/// Why a text could not be read: all its mistakes, or the first dozen.
#[derive(Clone, Debug, PartialEq)]
pub struct TextError {
    pub mistakes: Vec<Mistake>,
}

impl TextError {
    fn one(text: &str) -> TextError {
        TextError {
            mistakes: vec![Mistake {
                bar: None,
                line: 0,
                text: text.to_owned(),
            }],
        }
    }
}

impl fmt::Display for TextError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        for (i, mistake) in self.mistakes.iter().enumerate() {
            if i > 0 {
                f.write_str("\n")?;
            }
            mistake.fmt(f)?;
        }
        Ok(())
    }
}

impl std::error::Error for TextError {}

impl Reading {
    /// All of it as exact text, with the tempo and the names.
    pub fn exact_text(&self) -> String {
        let mut out = String::new();
        for (what, name) in [("title", &self.title), ("artist", &self.artist)] {
            let words: Vec<&str> = name.split_whitespace().collect();
            if !words.is_empty() {
                out.push_str(&format!("{what} {}\n", words.join(" ")));
            }
        }
        if let Some(tempo) = self.tempo {
            out.push_str(&format!("tempo {tempo}\n"));
        }
        out + &exact_text(&self.notes, &self.frame)
    }
}

/// Notes as the exact text. Those before or after the frame's bars are left out.
pub fn exact_text(notes: &[TabNote], frame: &Frame) -> String {
    write::write(notes, frame)
}

/// Notes as people draw them: lines of dashes with numbers on them. What such a tab has no sign for
/// is left out.
pub fn drawn_text(notes: &[TabNote], frame: &Frame, how: &Drawing) -> String {
    draw::draw(notes, frame, how)
}

/// Either form: the exact one, or a drawn one so many letters wide.
pub fn tab_text(notes: &[TabNote], frame: &Frame, exact: bool, width: usize) -> String {
    match exact {
        true => exact_text(notes, frame),
        false => {
            let how = Drawing {
                width,
                ..Drawing::default()
            };
            drawn_text(notes, frame, &how)
        }
    }
}

/// Reads a tab in either form: the exact one, or one as people draw it.
pub fn read_text(text: &str, frame: &Frame) -> Result<Reading, TextError> {
    // (A heading over some strings, `Bar 3:`, is no exact text.)
    drawn::read(text, frame).unwrap_or_else(|| match exact_text_at_all(text) {
        true => read_exact(text, frame),
        false => Err(TextError::one(
            "there is no tab in this text: one has 4 to 8 lines of dashes below each other, or \
             begins as 'bar 1:'",
        )),
    })
}

/// Whether there is something of the exact form in a text.
fn exact_text_at_all(text: &str) -> bool {
    let mut starts = text.lines().map(|l| l.trim_start().to_ascii_lowercase());
    starts.any(|l| {
        let word = l.split([' ', '\t', '=', ':']).next().unwrap_or("");
        let rest = l[word.len()..].trim_start();
        let bar = matches!(word, "bar" | "bars") && rest.starts_with(|c: char| c.is_ascii_digit());
        bar || matches!(word, "q" | "e" | "s" | "h" | "w" | "t") && rest.contains(':')
    })
}

/// Reads the exact form. `frame` is what it is read for: the strings, bars and metres a text
/// need not say.
pub fn read_exact(text: &str, frame: &Frame) -> Result<Reading, TextError> {
    read::read(text, frame)
}
