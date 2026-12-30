//! What a page sees of the one chain it shows: what each effect does, and the latest frames
//! behind one of them.

use super::unit::Sound;
use super::Place;
use crate::midi::BLOCK;

/// How many frames of the watched effect are kept.
pub const WATCHED_FRAMES: usize = 2048;

pub(super) struct Watched {
    pub place: Place,
    /// The effect whose sound is kept.
    id: u32,
    /// A ring, mono.
    ring: [f32; WATCHED_FRAMES],
    /// Frames written since it was made.
    written: u64,
    /// The effect was run in this block.
    heard: bool,
}

impl Watched {
    pub fn new() -> Watched {
        Watched {
            place: Place::Song,
            id: 0,
            ring: [0.0; WATCHED_FRAMES],
            written: 0,
            heard: false,
        }
    }

    pub fn turn_to(&mut self, place: Place, id: u32) {
        if (place, id) != (self.place, self.id) {
            self.ring.fill(0.0);
        }
        (self.place, self.id) = (place, id);
    }

    /// The sound behind an effect.
    pub fn hear(&mut self, id: u32, sound: &Sound) {
        if id != self.id {
            return;
        }
        let mono = |i: usize| 0.5 * (sound.0[i] + sound.1[i]);
        self.write(mono);
        self.heard = true;
    }

    fn write(&mut self, sample: impl Fn(usize) -> f32) {
        let at = self.written as usize % WATCHED_FRAMES;
        for (i, x) in self.ring[at..at + BLOCK].iter_mut().enumerate() {
            *x = sample(i);
        }
        self.written += BLOCK as u64;
    }

    /// The block is over: silence, if the effect was not run.
    pub fn next_block(&mut self) {
        if !std::mem::take(&mut self.heard) {
            self.write(|_| 0.0);
        }
    }

    /// Frames written so far.
    pub fn written(&self) -> u64 {
        self.written
    }

    /// The latest frames, oldest first, as many as fit.
    pub fn read(&self, out: &mut [f32]) -> usize {
        let count = out.len().min(WATCHED_FRAMES);
        let start = self.written as usize + WATCHED_FRAMES - count;
        for (i, x) in out[..count].iter_mut().enumerate() {
            *x = self.ring[(start + i) % WATCHED_FRAMES];
        }
        count
    }
}
