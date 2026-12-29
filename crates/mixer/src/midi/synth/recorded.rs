//! What the recordings of a song ask of the synth: to go through the song once without a sound,
//! and to say of each note as it starts whether it is made, kept or played from memory.

use std::sync::Arc;

use cubed_midi::{Event, Receiver, Sequence, Sequencer, CHANNELS};

use super::{MidiSynth, MissingSounds, Route};
use crate::midi::recordings::{Cue, Key, Library, RecordingsStatus, Rehearsal, Strike};
use crate::midi::strip::Strip;
use crate::midi::voice::{frequency, NoteStart};

/// Frames the sequencer goes at a time: some hours, so that a file that is mostly a pause is soon
/// gone through. How a song is cut into blocks makes no difference to any event.
const STRETCH: usize = 1 << 30;

impl MidiSynth {
    /// Sends the events of a song to where its notes start, with nothing rendered, and takes the
    /// memory for its recordings. The synth is as new afterwards. Allocates: off the audio thread.
    pub(crate) fn rehearse(&mut self, sequence: &Arc<Sequence>, megabytes: u16) {
        self.rehearsal = Some(Box::new(Rehearsal::new(self.rate)));
        let mut sequencer = Sequencer::new(sequence.clone(), self.rate as f64);
        sequencer.play();
        let mut start = 0;
        let full = |r: &Option<Box<Rehearsal>>| r.as_ref().is_some_and(|r| r.is_full());
        while sequencer.is_playing() && !full(&self.rehearsal) {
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
        self.pace.speed = speed as f32;
        if let Some(library) = &mut self.library {
            library.set_speed(speed as f32);
            library.set_looped(looped);
        }
    }

    /// As [`event`](Self::event), of a song: `number` is the event's place in it
    /// ([`Sequencer::advance_numbered`](cubed_midi::Sequencer::advance_numbered)), by which a
    /// note finds its recording.
    pub(crate) fn song_event(&mut self, frame: usize, number: Option<u32>, event: Event<'_>) {
        self.event = number;
        self.event(frame, event);
        self.event = None;
    }

    /// Asks the library what a voice does with the note that started on it.
    pub(super) fn cue(&mut self, part: usize, voice: usize, note: &NoteStart) {
        // Only a note of the song, not one that a message on top of it strikes.
        let (Some(library), Some(event)) = (&mut self.library, self.event) else {
            return;
        };
        let (sound, part) = (&self.sounds[part], &mut self.parts[part]);
        let strip = &self.strips[part.channel as usize];
        let kept = part.recorded().takes > 0;
        let key = Key::of(sound, note, strip).filter(|_| kept);
        let strike = Strike {
            frequency: frequency(note.note + strip.pitch_now()),
            level: part.recorded().loudness(note.velocity),
            after: part.recorded().after,
        };
        let cue = library.cue(event, key, &strike);
        if !matches!(cue, Cue::Live) {
            part.cue(voice, cue, key);
        }
    }

    /// What the song's recordings hold and have saved so far; `None` where there are none.
    pub fn recordings(&self) -> Option<RecordingsStatus> {
        self.library.as_ref().map(|library| library.status())
    }
}

#[cfg(test)]
mod laws;
#[cfg(test)]
mod tests;
