//! A song gone through once without a sound, to learn what its notes will be.

use std::sync::Arc;

use cubed_midi::{Receiver, Sequence, Sequencer, CHANNELS};

use super::{MidiSynth, MissingSounds, Route};
use crate::midi::recordings::{Library, Rehearsal};
use crate::midi::strip::Strip;

/// Frames the sequencer goes at a time: more than 20 seconds. How a song is cut into blocks makes
/// no difference to any event.
const STRETCH: usize = 1 << 20;

impl MidiSynth {
    /// Sends the events of a song to where its notes start, with nothing rendered, and takes the
    /// memory for its recordings. The synth is as new afterwards. Allocates: off the audio thread.
    pub(crate) fn rehearse(&mut self, sequence: &Arc<Sequence>, megabytes: u16) {
        self.rehearsal = Some(Box::new(Rehearsal::new(self.rate)));
        let mut sequencer = Sequencer::new(sequence.clone(), self.rate as f64);
        sequencer.play();
        let mut start = 0;
        while sequencer.is_playing() {
            sequencer.advance_numbered(STRETCH, |frame, number, event| {
                if let Some(rehearsal) = &mut self.rehearsal {
                    rehearsal.now = start + frame as u64;
                    rehearsal.event = number;
                }
                self.event(0, event);
            });
            start += STRETCH as u64;
        }
        let rehearsal = self.rehearsal.take();
        self.library = rehearsal.map(|r| Box::new(Library::new(*r, self.rate, megabytes)));

        self.receiver = Receiver::new();
        self.strips = vec![Strip::new(self.rate); CHANNELS];
        self.routes = [Route::NONE; CHANNELS];
        self.missing = Arc::<MissingSounds>::default();
        self.key_events.clear();
        for channel in 0..CHANNELS {
            self.follow(channel);
        }
    }

    /// How fast the song goes, and whether it goes round.
    pub(crate) fn follow_song(&mut self, speed: f64, looped: bool) {
        if let Some(library) = &mut self.library {
            library.set_speed(speed as f32);
            library.set_looped(looped);
        }
    }
}

#[cfg(test)]
mod tests;
