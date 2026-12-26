//! Where the song's beat is, for what is to keep time with it.

use super::Sequencer;

/// The song's beat from a frame of a block on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Beats {
    /// The frame of the block it begins at.
    pub frame: usize,
    /// Quarter notes from the start of the song to there.
    pub place: f64,
    /// Quarter notes a minute as they are heard, the tempo scale included: over the rest of the
    /// block, so that its end is where the song's is.
    pub bpm: f64,
}

impl Sequencer {
    /// The beat over the next `frames` frames: what it is at the first, and, where the tempo
    /// changes in the block or a loop goes back, from there on. For [`advance`](Self::advance)
    /// has them still before it. While the song is stopped it is where it stands.
    pub fn beats(&self, frames: usize) -> (Beats, Option<Beats>) {
        let tempo = &self.sequence.tempo;
        let start = self.seconds();
        let written = tempo.bpm_at(tempo.tick_at(start));
        let now = Beats {
            frame: 0,
            place: tempo.quarters_at(start),
            bpm: written * self.scale,
        };
        if !self.playing || frames == 0 {
            return (now, None);
        }
        let a_frame = self.scale / self.rate;
        let end = start + frames as f64 * a_frame;
        let ahead = self.looping.as_ref().filter(|_| !self.past_loop);
        // The frame a time is on, as an event's is.
        let frame_of = |seconds: f64| self.frame_of(seconds).saturating_sub(self.frame);
        let in_block = |frame: &i64| (1..frames as i64).contains(frame);
        if let Some(l) = ahead.filter(|l| l.end <= end) {
            let frame = frame_of(l.end).max(0);
            if frame < frames as i64 {
                let bpm = tempo.bpm_at(tempo.tick_at(l.start)) * self.scale;
                // (The loop ends somewhere in a frame.)
                let since = frame as f64 - (l.end - start) / a_frame;
                let back = Beats {
                    frame: frame as usize,
                    place: tempo.quarters_at(l.start) + since * bpm / 60.0 / self.rate,
                    bpm,
                };
                // (It may be at its end already, and has not gone back yet.)
                return if frame == 0 {
                    (back, None)
                } else {
                    (now, Some(back))
                };
            }
        }
        let changes = tempo.next_change(start).filter(|at| *at < end);
        let Some(frame) = changes.map(frame_of).filter(in_block) else {
            return (now, None);
        };
        let from = start + frame as f64 * a_frame;
        let place = tempo.quarters_at(from);
        let minutes = (frames as i64 - frame) as f64 / self.rate / 60.0;
        let then = Beats {
            frame: frame as usize,
            place,
            bpm: (tempo.quarters_at(end) - place) / minutes,
        };
        (now, Some(then))
    }
}
