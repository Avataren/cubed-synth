//! The wave table of an instrument, played for one note.

use cubed_sid::gt_note_freq_reg;
use cubed_sid::song::TableRow;

use super::super::text::{Note, Step, Table};
use super::{row, Lost, JUMP, LONGEST};

const FRAMES: u32 = 127;
/// Where a slide depends on the key, it is the one of the middle C.
const KEY: u8 = 48;

/// What a frame does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Frame {
    pub wave: u8,
    pub note: Note,
    pub slide: i32,
    /// The player's own vibrato rests in it.
    pub busy: bool,
}

pub(super) const REST: Frame = Frame {
    wave: 0,
    note: Note::Before,
    slide: 0,
    busy: false,
};

/// The wave table being played for one note.
struct Playing<'a> {
    speeds: &'a [TableRow],
    lost: &'a mut Lost,
    freq: u16,
    last_note: u8,
    vib_time: u8,
    /// The waveform, and whether the oscillator stands still.
    wave: u8,
    still: bool,
    /// The frames of a glide or of a vibrato depend on where the pitch is.
    by_pitch: bool,
    by_swing: bool,
}

impl Playing<'_> {
    /// What a row of the speed table adds in a frame.
    fn speed(&mut self, at: u8) -> u16 {
        let Some(row) = row(self.speeds, at.into()) else {
            return 0;
        };
        let speed = u16::from_be_bytes([row.left, row.right]);
        if speed < 0x8000 {
            return speed;
        }
        self.lost
            .say("a slide that is wider for higher keys has the width of the middle C");
        self.step().checked_shr(row.right.into()).unwrap_or(0)
    }

    /// From the note that was set last to the next.
    fn step(&self) -> u16 {
        let next = gt_note_freq_reg(self.last_note.wrapping_add(1));
        next.wrapping_sub(gt_note_freq_reg(self.last_note))
    }

    fn slide(&mut self, by: i32) -> i32 {
        let by = by.clamp(-0x7FFF, 0x7FFF);
        self.freq = self.freq.wrapping_add(by as u16);
        by
    }

    /// A glide to the note that was struck.
    fn glide(&mut self, at: u8) -> i32 {
        self.by_pitch = true;
        let (from, to) = (i32::from(self.freq), i32::from(gt_note_freq_reg(KEY)));
        let speed = if at == 0 {
            0xFFFF
        } else {
            i32::from(self.speed(at))
        };
        self.slide((to - from).clamp(-speed, speed))
    }

    fn vibrato(&mut self, at: u8) -> i32 {
        self.by_swing = true;
        let row = row(self.speeds, at.into()).unwrap_or_default();
        let (turn, step) = match row.left {
            0x80.. => {
                self.lost
                    .say("a vibrato that is wider for higher keys has the width of the middle C");
                let step = self.step().checked_shr(row.right.into()).unwrap_or(0);
                (row.left & 0x7F, i32::from(step))
            }
            turn => (turn, i32::from(row.right)),
        };
        if self.vib_time < 0x80 && self.vib_time > turn {
            self.vib_time ^= 0xFF;
        }
        self.vib_time = self.vib_time.wrapping_add(2);
        self.slide(if self.vib_time & 1 != 0 { -step } else { step })
    }

    /// The note column of a row.
    fn note(&mut self, right: u8) -> Note {
        let note = match right {
            0x80 => return Note::Before,
            0x81.. => Note::Fixed(i32::from(right & 0x7F)),
            // (It counts to 128 and begins anew, so that what is over 95 leads down.)
            0x60.. => Note::Key(i32::from(right) - 0x80),
            _ => Note::Key(right.into()),
        };
        self.last_note = match note {
            Note::Fixed(n) => n as u8,
            Note::Key(n) => (i32::from(KEY) + n) as u8 & 0x7F,
            Note::Before => self.last_note,
        };
        self.freq = gt_note_freq_reg(self.last_note);
        self.vib_time = 0;
        match note {
            // (Over the highest note of its table there is nothing: the oscillator stands still.)
            Note::Fixed(n) => {
                self.still = n > 95;
                Note::Fixed(n.min(95))
            }
            note => {
                self.still = false;
                note
            }
        }
    }

    /// A row with a waveform (0: the one before) and a note.
    fn step_to(&mut self, wave: u8, right: u8) -> Frame {
        let stood = self.still;
        let note = self.note(right);
        if wave != 0 {
            self.wave = wave;
        }
        Frame {
            wave: match self.still {
                true => 0xE0 | self.wave & 15,
                false if stood => self.wave,
                false => wave,
            },
            note,
            busy: note != Note::Before,
            ..REST
        }
    }

    /// A command in the place of a waveform.
    fn command(&mut self, command: u8, parameter: u8) -> Frame {
        let mut frame = Frame { busy: true, ..REST };
        match command {
            1 => {
                let by = self.speed(parameter).into();
                frame.slide = self.slide(by);
            }
            2 => {
                let by = -i32::from(self.speed(parameter));
                frame.slide = self.slide(by);
            }
            3 => frame.slide = self.glide(parameter),
            4 => frame.slide = self.vibrato(parameter),
            7 => {
                self.wave = control(parameter);
                frame.wave = self.wave;
            }
            5 | 6 => self.lost.say("its wave table changes the envelope"),
            9 => self.lost.say("its wave table starts another pulse table"),
            0xA..=0xC => self.lost.say("its wave table changes the filter"),
            0xD => self.lost.say("its wave table changes the volume"),
            _ => {}
        }
        frame
    }
}

/// A control byte as a row has it: one without a waveform is silent.
fn control(byte: u8) -> u8 {
    if byte < 0x10 {
        0xE0 | byte
    } else {
        byte
    }
}

/// The frames of a wave table and the one it goes back to (`None`: the last holds).
pub(super) fn play(
    wave: &[TableRow],
    speeds: &[TableRow],
    pointer: u8,
    lost: &mut Lost,
) -> (Vec<Frame>, Option<usize>) {
    let mut p = Playing {
        speeds,
        lost,
        freq: gt_note_freq_reg(KEY),
        last_note: KEY,
        vib_time: 0,
        wave: 0,
        still: false,
        by_pitch: false,
        by_swing: false,
    };
    let mut frames: Vec<Frame> = Vec::new();
    // What the player was like when it came to a row: the row, the swing, the pitch.
    let mut seen: Vec<(usize, u8, u16, usize)> = Vec::new();
    let mut at = usize::from(pointer);
    while frames.len() < LONGEST {
        let Some(mut now) = row(wave, at) else {
            return (frames, None);
        };
        if now.left == JUMP {
            at = now.right.into();
            now = match row(wave, at) {
                Some(row) if row.left != JUMP => row,
                _ => return (frames, None),
            };
            let same = seen.iter().find(|(row, swing, pitch, _)| {
                let swings = !p.by_swing || *swing == p.vib_time;
                *row == at && swings && (!p.by_pitch || *pitch == p.freq)
            });
            if let Some((.., back)) = same {
                return (frames, Some(*back));
            }
        }
        seen.push((at, p.vib_time, p.freq, frames.len()));
        match now.left {
            wait @ 0x01..=0x0F => {
                frames.extend(std::iter::repeat_n(REST, wait.into()));
                frames.push(p.step_to(0, now.right));
            }
            0xF0.. => {
                let frame = p.command(now.left & 0x0F, now.right);
                frames.push(frame);
            }
            wave => frames.push(p.step_to(wave, now.right)),
        }
        at += 1;
    }
    p.lost
        .say("its wave table does not come back to where it was: the first 40 seconds are here");
    (frames, None)
}

/// Frames as rows of the node: one that changes nothing makes the row before it longer. With a
/// vibrato of its own a frame that sets the same note once more is one: the vibrato rests in it
/// and begins anew.
pub(super) fn rows(frames: &[Frame], back: Option<usize>, vibrato: bool) -> Table<Step> {
    let mut table = Table {
        rows: Vec::<Step>::new(),
        back: 0,
    };
    // What is known of the state before a frame: nothing at the start, and nothing where a
    // round begins, which is entered from two sides.
    let (mut wave, mut note) = (0, None);
    for (i, frame) in frames.iter().enumerate() {
        let entry = back == Some(i);
        if entry {
            (wave, note) = (0, None);
            table.back = table.rows.len() + 1;
        }
        let same_wave = frame.wave == 0 || frame.wave == wave;
        let same_note = frame.note == Note::Before || Some(frame.note) == note && !vibrato;
        if frame.wave != 0 {
            wave = frame.wave;
        }
        match (frame.slide, frame.note) {
            (0, Note::Before) => {}
            (0, set) => note = Some(set),
            _ => note = None,
        }
        match table.rows.last_mut() {
            Some(row)
                if !entry
                    && same_wave
                    && same_note
                    && row.slide == frame.slide
                    && row.frames < FRAMES =>
            {
                row.frames += 1
            }
            _ => table.rows.push(Step {
                wave: frame.wave,
                note: frame.note,
                slide: frame.slide,
                frames: 1,
            }),
        }
    }
    let stays = |row: &Step| row.wave == 0 && row.note == Note::Before && row.slide == 0;
    if table.back > 1 && table.rows[table.back - 1..].iter().all(stays) {
        table.rows.truncate(table.back - 1);
        table.back = 0;
    }
    if table.back == 0 {
        // The last row stands for ever: what slid stops.
        match table.rows.last_mut() {
            Some(row) if row.slide == 0 => row.frames = 1,
            _ => table.rows.push(Step {
                wave: 0,
                note: Note::Before,
                slide: 0,
                frames: 1,
            }),
        }
    }
    table
}

/// The frames before the instrument's own vibrato begins, as the node counts them: without a note's
/// first one and without those that set a note. `None` if it never does. `own_frame`: the note has
/// a frame before the wave table's first.
pub(super) fn vibrato_after(
    frames: &[Frame],
    back: Option<usize>,
    delay: u8,
    own_frame: bool,
) -> Option<usize> {
    let mut wait = delay;
    let (mut at, mut counted) = (0, 0);
    for frame in 1..LONGEST {
        let now = frames.get(at).copied().unwrap_or(REST);
        at += 1;
        if at == frames.len() {
            at = back.unwrap_or(at);
        }
        if !now.busy {
            if wait <= 1 {
                return Some(counted);
            }
            wait -= 1;
        }
        counted += usize::from(now.note == Note::Before && (own_frame || frame > 1));
    }
    None
}
