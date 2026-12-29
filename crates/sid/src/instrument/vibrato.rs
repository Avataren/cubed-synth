//! The vibrato: a triangle of so many steps, one a frame, first up from the note, then down and up.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Vibrato {
    /// Its depth is steps of the frequency register that a frame adds or takes away, as the old
    /// players have it: a semitone on a low note is a few cents on a high one. As there, a row that
    /// sets a note starts it anew. If not, the depth is cents to either side, and it goes on over the
    /// notes of an arpeggio.
    pub in_steps: bool,
    /// Frames each way.
    pub frames: u8,
    /// Frames before it begins, the note's first not counted.
    pub delay: u8,
}

impl Default for Vibrato {
    fn default() -> Vibrato {
        Vibrato {
            in_steps: false,
            frames: 4,
            delay: 16,
        }
    }
}

/// Where the vibrato is.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Swing {
    /// The note's first frame is still to come.
    fresh: bool,
    wait: u8,
    /// Steps from where it began.
    at: i32,
    up: bool,
    left: u8,
    /// Frames each way of the triangle that it is on; 0 where it has not begun.
    each_way: u8,
    /// Where it is in this frame and where it was in the one before: steps from the note, or parts
    /// of the depth, -1 to 1.
    now: f64,
    before: f64,
}

impl Swing {
    /// A new note; `fresh`: the next step is that of its first frame.
    pub(super) fn begin(&mut self, vibrato: &Vibrato, fresh: bool) {
        *self = Swing {
            fresh,
            wait: vibrato.delay,
            ..Swing::default()
        };
    }

    /// The next frame of the tables; `noted`: a row of the wave table sets a note in it.
    pub(super) fn step(&mut self, vibrato: &Vibrato, noted: bool) {
        self.before = self.now;
        if noted && vibrato.in_steps {
            (self.now, self.before, self.each_way) = (0.0, 0.0, 0);
            self.fresh = false;
            return;
        }
        if std::mem::take(&mut self.fresh) {
            return;
        }
        if self.wait > 0 {
            self.wait -= 1;
            return;
        }
        let frames = vibrato.frames.max(1);
        let first = (frames / 2).max(1);
        if self.each_way != frames {
            (self.each_way, self.up, self.left, self.at) = (frames, true, first, 0);
        } else if self.left == 0 {
            (self.up, self.left) = (!self.up, frames);
        }
        self.left -= 1;
        self.at += if self.up { 1 } else { -1 };
        self.now = if vibrato.in_steps {
            f64::from(self.at)
        } else {
            // An odd number of frames each way does not lie evenly around the note by itself.
            let half = f64::from(frames) / 2.0;
            (f64::from(self.at) - (f64::from(first) - half)) / half
        };
    }

    /// How far it moves the pitch: cents, and steps of the register. `part` is how much of the way
    /// from the frame before is gone; none where the pitch moves with the frames.
    pub(super) fn at(&self, vibrato: &Vibrato, depth: f64, part: Option<f64>) -> (f64, f64) {
        let place = match part {
            Some(part) => self.before + (self.now - self.before) * part,
            None => self.now,
        };
        if vibrato.in_steps {
            (0.0, place * depth)
        } else {
            (place * depth, 0.0)
        }
    }
}
