//! Guitar tabs: files and texts read into notes, and notes written as text.
//!
//! * [`text`]: a stretch of a track as a tab in text. The **exact** form ([`exact_text`],
//!   [`read_exact`]) keeps all of every note and can be written by hand; `FORMAT.md` beside this
//!   crate describes it.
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
