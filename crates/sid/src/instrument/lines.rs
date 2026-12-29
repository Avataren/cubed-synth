//! Tables, and the lines that the pulse width and the cutoff go along.

/// Rows, how many of them are used, and which comes after the last.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Table<R, const N: usize> {
    pub rows: [R; N],
    pub count: usize,
    /// The row it goes back to, counted from 1; 0: it stays at the end.
    pub back: usize,
}

impl<R: Copy + Default, const N: usize> Default for Table<R, N> {
    fn default() -> Self {
        Table {
            rows: [R::default(); N],
            count: 0,
            back: 0,
        }
    }
}

impl<R, const N: usize> Table<R, N> {
    pub(super) fn count(&self) -> usize {
        self.count.min(N)
    }

    /// The row it goes back to after the last, counted from 0. (One it does not have is none.)
    pub(super) fn back(&self) -> Option<usize> {
        self.back.checked_sub(1).filter(|row| *row < self.count())
    }

    pub(super) fn after(&self, row: usize) -> Option<usize> {
        if row + 1 < self.count() {
            Some(row + 1)
        } else {
            self.back()
        }
    }
}

/// A line to a value, in equal steps over some frames; 0 frames: it is there at once, and the next
/// one begins in the same frame.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Line {
    pub to: i16,
    pub frames: u8,
}

/// The most lines that begin in one frame: a table that goes round in no time ends there.
const AT_ONCE: usize = 8;

/// A value on its way along the lines of a table, from 0 where it begins.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Sweep {
    row: Option<usize>,
    /// Frames of the row that have been played.
    done: u8,
    ended: bool,
    from: f64,
    value: f64,
}

impl Sweep {
    pub(super) fn begin(&mut self) {
        *self = Sweep::default();
    }

    pub(super) fn value(&self) -> f64 {
        self.value
    }

    /// The next frame.
    pub(super) fn step<const N: usize>(&mut self, table: &Table<Line, N>) {
        for _ in 0..AT_ONCE {
            if self.ended {
                return;
            }
            // (A row may have become shorter since the last frame.)
            let stands = self.row.filter(|row| self.done < table.rows[*row].frames);
            let row = match (stands, self.row) {
                (Some(row), _) => row,
                (None, before) => {
                    let next = match before {
                        Some(row) => table.after(row),
                        None => Some(0).filter(|_| table.count() > 0),
                    };
                    let Some(next) = next else {
                        self.ended = true;
                        return;
                    };
                    (self.row, self.done, self.from) = (Some(next), 0, self.value);
                    next
                }
            };
            let Line { to, frames } = table.rows[row];
            if frames == 0 {
                self.value = f64::from(to);
                continue;
            }
            self.done += 1;
            let way = f64::from(to) - self.from;
            self.value = self.from + way * f64::from(self.done) / f64::from(frames);
            return;
        }
    }
}
