//! How whoever blows gives way between two notes that belong together.
//!
//! In a line of a wind instrument the notes are not begun one by one. The breath goes on, softer
//! for a moment while the fingers or the lips find the next note, and is there again. A host that
//! knows of such a line plays it on one voice and says block by block how far the breath is down
//! ([`AutomationFrame::breathe`](crate::AutomationFrame::breathe)); the nodes that are blown make
//! of it what their instrument would. To all others it is nothing, and so is the default: a
//! breath that never gives way.

/// See the module docs.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Breath {
    /// How far under the note it is where the block begins and where it ends, in dB of what is
    /// heard; 0 is all of the breath.
    pub from: f32,
    pub to: f32,
    /// Another number for every note that was [joined](crate::AutomationFrame::join) to the one
    /// before it on the voice: from then on the velocity is that of the new one.
    pub joined: u32,
}

impl Breath {
    /// How far down it is `frame` frames into a block of `frames`, in dB.
    #[inline]
    pub fn at(&self, frame: usize, frames: usize) -> f32 {
        if self.from == 0.0 && self.to == 0.0 {
            return 0.0;
        }
        self.from + (self.to - self.from) * frame as f32 / frames.max(1) as f32
    }
}

/// What the blown nodes keep of it.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Line {
    pub breath: Breath,
    /// The joined note that was dealt with last.
    seen: u32,
}

impl Line {
    /// Whether a note was joined since this was asked last.
    pub fn joins(&mut self) -> bool {
        std::mem::replace(&mut self.seen, self.breath.joined) != self.breath.joined
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_breath_goes_straight_from_one_end_of_a_block_to_the_other() {
        let breath = Breath {
            from: 2.0,
            to: 10.0,
            joined: 0,
        };
        assert_eq!(breath.at(0, 128), 2.0);
        assert_eq!(breath.at(64, 128), 6.0);
        assert_eq!(Breath::default().at(64, 128), 0.0);
    }

    #[test]
    fn a_joined_note_is_told_once() {
        let mut line = Line::default();
        assert!(!line.joins());
        line.breath.joined = 1;
        assert!(line.joins());
        assert!(!line.joins());
    }
}
