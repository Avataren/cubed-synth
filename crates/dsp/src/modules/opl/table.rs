//! The table of notes that a player steps through while a key is held: arpeggios, falls, and what
//! gives a drum its beat.

use super::panel::*;

/// How a row means its note.
const FIXED: f32 = 1.0;
const AS_BEFORE: f32 = 2.0;

pub struct Table {
    /// The row that stands, and how many steps it still does.
    row: usize,
    left: f64,
    /// Its note: semitones from the key, or from C-0 whatever key it is.
    pub note: f32,
    pub fixed: bool,
    /// What it adds to the operators that bend others.
    pub modulation: f32,
}

impl Table {
    pub fn new() -> Table {
        Table {
            row: 0,
            left: f64::INFINITY,
            note: 0.0,
            fixed: false,
            modulation: 0.0,
        }
    }

    fn rows(set: &[f32; PARAMS_LEN]) -> usize {
        (set[ROWS] as usize).min(ROWS_MOST)
    }

    /// From the first row.
    pub fn start(&mut self, set: &[f32; PARAMS_LEN]) {
        *self = Table::new();
        if Self::rows(set) > 0 {
            self.enter(0, set);
        }
    }

    fn enter(&mut self, row: usize, set: &[f32; PARAMS_LEN]) {
        let [note, meant, steps, modulation] =
            std::array::from_fn(|k| set[TABLE + PER_ROW * row + k]);
        self.row = row;
        self.left += steps as f64;
        if self.left.is_infinite() {
            self.left = steps as f64;
        }
        self.modulation = modulation;
        if meant != AS_BEFORE {
            (self.note, self.fixed) = (note, meant == FIXED);
        }
    }

    /// Frames until the next row, at `pace` steps a frame.
    pub fn wait(&self, pace: f64) -> usize {
        // (Less a trace, so that how a block is cut does not show in the rounding.)
        (self.left / pace - 1e-6).ceil().clamp(0.0, 1e9) as usize
    }

    /// `frames` pass, no more than [`wait`](Self::wait) said.
    pub fn pass(&mut self, frames: usize, pace: f64) {
        self.left -= frames as f64 * pace;
    }

    /// The next row, if it is time.
    pub fn turn(&mut self, set: &[f32; PARAMS_LEN]) -> bool {
        if self.left > 1e-9 {
            return false;
        }
        let (rows, back) = (Self::rows(set), set[LOOP] as usize);
        let next = if self.row + 1 < rows {
            self.row + 1
        } else if (1..=rows).contains(&back) {
            back - 1
        } else {
            // The last one stays.
            self.left = f64::INFINITY;
            return false;
        };
        self.enter(next, set);
        true
    }
}
