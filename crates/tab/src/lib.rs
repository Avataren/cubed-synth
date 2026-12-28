//! Guitar tabs: files and texts read into notes, and notes written as text.
//!
//! * [`text`]: a stretch of a track as a tab in text. The **exact** form ([`exact_text`],
//!   [`read_exact`]) keeps all of every note and can be written by hand; `FORMAT.md` beside this
//!   crate describes it. The **drawn** one is the tab of the web, `e|--5h7--|` ([`drawn_text`]
//!   writes it); [`read_text`] reads either, and guesses the lengths that a drawn one leaves out.
//! * [`gp`]: the files of Guitar Pro 3 to 8, read into a [`Score`]: bars, voices and beats as they
//!   are written, with what was left out counted. [`Score::sound`] gives the notes of a track.
//!
//! How a note is played is `cubed_tracker`'s [`Play`](cubed_tracker::native::tab::Play), and its
//! strings are a [`Fretboard`](cubed_tracker::native::tab::Fretboard). No audio is made here.

pub mod frac;
pub mod gp;
mod harmonic;
pub mod order;
pub mod score;
pub mod sound;
pub mod stretch;
pub mod text;

pub use cubed_tracker::native::tab;
pub use frac::Frac;
pub use score::Score;
pub use sound::Sound;
pub use stretch::{Bar, Frame, TabNote, QUARTER, VELOCITY};
pub use text::{
    drawn_text, exact_text, read_exact, read_text, tab_text, Drawing, DrawnBar, Mistake, OpenTie,
    Reading, TextError,
};
