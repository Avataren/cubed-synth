//! One [`MidiSynth`] takes the place of another in the middle of a song: the same song, on other
//! sounds.

use cubed_midi::CHANNELS;

use super::{BuiltSound, KeysDown, MidiSynth};
use crate::midi::part::HeldNote;

/// A note that was struck so long ago is not struck again where a stroke is all there is of it.
const STRUCK_SECONDS: f32 = 0.25;

/// Whether General MIDI's program is struck or plucked: what is heard of a long note is its
/// beginning, and it dies away with the key down.
fn dies_away(program: u8) -> bool {
    matches!(program, 0..=15 | 24..=39 | 45..=47 | 55 | 104..=108 | 112..=119)
}

impl MidiSynth {
    /// Goes on where `old` is: every channel as it is set there, muted or not, and the keys that
    /// are down there. `old` keeps what it plays; it wants to be rendered on for a moment, and
    /// to [let go](Self::let_go). Between two blocks. Neither allocates nor frees.
    pub(crate) fn take_over(&mut self, old: &MidiSynth) {
        self.receiver.clone_from(&old.receiver);
        self.clock = old.clock;
        self.pace.beat = old.pace.beat;
        self.pace.speed = old.pace.speed;
        self.levels = old.levels;
        (self.effects, self.sending) = (old.effects, old.sending);
        self.set_scopes(old.scopes_on);
        for (ours, theirs) in self.strips.iter_mut().zip(&old.strips) {
            ours.audible.clone_from(&theirs.audible);
        }
        self.follow_all();
        for channel in 0..CHANNELS {
            self.strike_held(channel, old);
        }
    }

    /// Strikes the notes that `old` holds on a channel, in the order they began.
    fn strike_held(&mut self, channel: usize, old: &MidiSynth) {
        let state = &self.receiver.channels[channel as u8];
        if state.drums {
            return;
        }
        let struck = dies_away(state.program);
        let mono = |b: usize| matches!(&self.built[b].sound, BuiltSound::Melodic(m) if m.mono);
        if self.routes[channel].built.is_some_and(mono) {
            // The keys that wait under the one that sounds.
            self.routes[channel].down = old.routes[channel].down;
        }
        let mut last = 0;
        while let Some(held) = old.next_held(channel, last) {
            last = held.order;
            if struck && held.age as f32 > STRUCK_SECONDS * self.rate {
                continue;
            }
            self.note_on(channel, held.key, held.velocity, None);
            let pressure = self.receiver.keys().pressure(channel as u8, held.key);
            for part in self.parts_of(channel) {
                if held.pedalled {
                    self.parts[part].pedal(held.key);
                }
                if pressure > 0 {
                    self.parts[part].press(held.key, pressure);
                }
            }
        }
    }

    /// The oldest note of a channel that is held and younger than `order`.
    fn next_held(&self, channel: usize, order: u64) -> Option<HeldNote> {
        let parts = &self.parts[self.parts_of(channel)];
        let held = parts.iter().filter_map(|part| part.next_held(order));
        held.min_by_key(|note| note.order)
    }

    /// Every key comes up, and every pedal: what is held dies away as its sound does.
    pub(crate) fn let_go(&mut self) {
        for channel in 0..CHANNELS {
            self.routes[channel].down = KeysDown::default();
            self.stop_line(channel);
            for part in self.parts_of(channel) {
                let strip = &self.strips[channel];
                self.parts[part].release_all(strip.filled, strip, &self.pace);
            }
        }
    }
}
