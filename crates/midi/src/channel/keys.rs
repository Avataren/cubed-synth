//! Which notes sound: keys, pedals, mono mode, glides and exclusive drums.

use super::{Channel, Channels, SysExEffect, CHANNELS};
use crate::gm;
use crate::message::{cc, Message, DEFAULT_RELEASE};
use crate::sequence::Event;

/// What happens to a note, for the synth's voice allocator.
///
/// A key of a channel has one note at a time: struck again while it sounds, it
/// gets an `Off` and then a new `On`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyEvent {
    /// A note starts.
    On {
        channel: u8,
        key: u8,
        /// 1-127.
        velocity: u8,
        /// The key its pitch glides from (portamento), if it does.
        glide_from: Option<u8>,
    },
    /// The note of key `from` goes over to key `to` without a new attack: a
    /// legato note in mono mode, or one portamento control ties to the last.
    /// (An allocator without legato can end `from` and start `to`.)
    Slide {
        channel: u8,
        from: u8,
        to: u8,
        velocity: u8,
        /// The pitch glides there, in the portamento time; otherwise it steps.
        glide: bool,
    },
    /// The key came up and a pedal holds the note: it goes on, and is the first
    /// to give up when voices are short.
    Held { channel: u8, key: u8 },
    /// The note is let go and dies away as its sound does.
    Off { channel: u8, key: u8, velocity: u8 },
    /// The drum on this key falls silent at once, also if its key was let go
    /// long ago: another of its exclusive group was struck.
    Cut { channel: u8, key: u8 },
    /// Everything on the channel falls silent at once, notes that are dying away
    /// included.
    Silence { channel: u8 },
}

/// The keys mono mode can go back to.
const MONO_KEYS: usize = 16;

/// The keys of the sixteen channels: which are down, and which sound.
#[derive(Clone, Debug, Default)]
pub struct Keys {
    channels: [ChannelKeys; CHANNELS],
}

#[derive(Clone, Copy, Debug)]
struct ChannelKeys {
    /// Keys held by a finger, a bit each.
    down: u128,
    /// Keys whose note has started and not been let go: those down and those a
    /// pedal holds. In mono mode at most one.
    sounding: u128,
    /// Keys the sostenuto pedal caught.
    caught: u128,
    /// Aftertouch of each key.
    pressure: [u8; 128],
    /// The key struck last, where a glide starts.
    last: Option<u8>,
    /// The key portamento control named for the next note.
    glide_from: Option<u8>,
    /// The keys down in mono mode, the latest last.
    order: [u8; MONO_KEYS],
    order_len: usize,
    /// The velocity of the last strike in mono mode.
    velocity: u8,
}

impl Default for ChannelKeys {
    fn default() -> ChannelKeys {
        ChannelKeys {
            down: 0,
            sounding: 0,
            caught: 0,
            pressure: [0; 128],
            last: None,
            glide_from: None,
            order: [0; MONO_KEYS],
            order_len: 0,
            velocity: 0,
        }
    }
}

/// The keys in a set, lowest first.
fn keys_in(mut set: u128) -> impl Iterator<Item = u8> {
    std::iter::from_fn(move || {
        if set == 0 {
            return None;
        }
        let key = set.trailing_zeros() as u8;
        set &= set - 1;
        Some(key)
    })
}

impl ChannelKeys {
    /// Takes `key` out of the keys mono mode has down.
    fn forget(&mut self, key: u8) {
        let mut kept = 0;
        for i in 0..self.order_len {
            if self.order[i] != key {
                self.order[kept] = self.order[i];
                kept += 1;
            }
        }
        self.order_len = kept;
    }

    fn remember(&mut self, key: u8) {
        self.forget(key);
        if self.order_len == MONO_KEYS {
            self.order.copy_within(1.., 0);
            self.order_len -= 1;
        }
        self.order[self.order_len] = key;
        self.order_len += 1;
    }
}

impl Keys {
    fn of(&self, channel: u8) -> &ChannelKeys {
        &self.channels[(channel & 0x0F) as usize]
    }

    /// Whether a finger is on the key.
    pub fn is_down(&self, channel: u8, key: u8) -> bool {
        self.of(channel).down & (1 << (key & 0x7F)) != 0
    }

    /// The keys whose notes have started and not been let go (down, or held by a
    /// pedal), a bit each.
    pub fn sounding(&self, channel: u8) -> u128 {
        self.of(channel).sounding
    }

    /// The aftertouch of a key.
    pub fn pressure(&self, channel: u8, key: u8) -> u8 {
        self.of(channel).pressure[(key & 0x7F) as usize]
    }
}

/// The receiving end of a MIDI cable: [`Channels`], the keys, and what follows
/// for the notes. It takes messages, from a [`Sequencer`](crate::Sequencer) or
/// live, and hands [`KeyEvent`]s to `sink` as they come about. It has fixed
/// storage and never allocates.
///
/// Read `channels` after an event for the values a synth follows (gain, pan,
/// pitch, sends).
#[derive(Clone, Debug, Default)]
pub struct Receiver {
    /// The channels' state. To change it, send messages: the notes the pedals
    /// hold follow from those.
    pub channels: Channels,
    keys: Keys,
}

impl Receiver {
    pub fn new() -> Receiver {
        Receiver::default()
    }

    pub fn keys(&self) -> &Keys {
        &self.keys
    }

    /// Takes what a sequencer hands out.
    pub fn event(&mut self, event: Event<'_>, mut sink: impl FnMut(KeyEvent)) {
        match event {
            Event::Message(message) => self.message(message, sink),
            Event::SysEx(data) => self.sysex(data, sink),
            Event::Release { channels } => {
                for channel in (0..CHANNELS as u8).filter(|c| channels & (1 << c) != 0) {
                    self.release_all(channel, &mut sink);
                }
            }
            Event::Jump { state, cut } => {
                for channel in 0..CHANNELS as u8 {
                    if cut {
                        sink(KeyEvent::Silence { channel });
                    } else {
                        self.release_all(channel, &mut sink);
                    }
                }
                self.keys = Keys::default();
                self.channels = *state;
            }
        }
    }

    /// Takes a system exclusive (see [`Channels::sysex`]). A reset silences
    /// everything.
    pub fn sysex(&mut self, data: &[u8], sink: impl FnMut(KeyEvent)) {
        if self.channels.sysex(data) == SysExEffect::Reset {
            self.silence_all(sink);
        }
    }

    /// Takes a message.
    pub fn message(&mut self, message: Message, mut sink: impl FnMut(KeyEvent)) {
        match message.plain() {
            Message::NoteOn {
                channel,
                key,
                velocity,
            } => self.strike(channel & 0x0F, key & 0x7F, velocity.min(127), &mut sink),
            Message::NoteOff {
                channel,
                key,
                velocity,
            } => self.lift(channel & 0x0F, key & 0x7F, velocity.min(127), &mut sink),
            Message::PolyPressure {
                channel,
                key,
                pressure,
            } => self.keys_mut(channel).pressure[(key & 0x7F) as usize] = pressure & 0x7F,
            Message::ControlChange {
                channel,
                controller,
                value,
            } => self.control(channel & 0x0F, controller, value, &mut sink),
            Message::Reset => {
                self.channels.message(message);
                self.silence_all(sink);
            }
            other => self.channels.message(other),
        }
    }

    fn control(&mut self, channel: u8, controller: u8, value: u8, sink: &mut impl FnMut(KeyEvent)) {
        let before = self.channels[channel];
        self.channels.message(Message::ControlChange {
            channel,
            controller,
            value,
        });
        let now = self.channels[channel];
        if now.sostenuto && !before.sostenuto {
            // It holds the keys that are down as it is pressed, and no others.
            let keys = self.keys_mut(channel);
            keys.caught = keys.down & keys.sounding;
        } else if before.sostenuto && !now.sostenuto {
            self.keys_mut(channel).caught = 0;
        }
        if (before.sustained(), before.sostenuto) != (now.sustained(), now.sostenuto) {
            self.let_go_unheld(channel, sink);
        }
        match controller {
            cc::PORTAMENTO_CONTROL => self.keys_mut(channel).glide_from = Some(value & 0x7F),
            cc::ALL_SOUND_OFF => self.silence(channel, sink),
            cc::RESET_CONTROLLERS => self.keys_mut(channel).pressure = [0; 128],
            // The mode messages end the notes as well.
            cc::ALL_NOTES_OFF | cc::OMNI_OFF | cc::OMNI_ON | cc::MONO | cc::POLY => {
                self.lift_all(channel, sink);
            }
            _ => {}
        }
    }

    fn keys_mut(&mut self, channel: u8) -> &mut ChannelKeys {
        &mut self.keys.channels[(channel & 0x0F) as usize]
    }

    /// Whether a pedal keeps a key's note going without the finger.
    fn is_held(&self, channel: u8, key: u8) -> bool {
        self.channels[channel].sustained() || self.keys.of(channel).caught & (1 << key) != 0
    }

    fn strike(&mut self, channel: u8, key: u8, velocity: u8, sink: &mut impl FnMut(KeyEvent)) {
        let Channel {
            drums,
            mono,
            portamento,
            ..
        } = self.channels[channel];
        let keys = self.keys_mut(channel);
        let bit = 1u128 << key;
        let named = keys.glide_from.take().filter(|_| !drums);
        let last = keys.last.replace(key).filter(|_| portamento && !drums);
        keys.pressure[key as usize] = 0;

        // The note this one takes over: the one portamento control names, or in
        // mono mode the one that is there with its key still down.
        let tied = named.filter(|from| keys.sounding & (1 << from) != 0);
        let legato = (mono && !drums)
            .then(|| keys_in(keys.sounding & keys.down).next())
            .flatten();
        if mono && !drums {
            keys.remember(key);
            keys.velocity = velocity;
        }
        let from = tied.or(legato).filter(|from| *from != key);
        if let Some(from) = from {
            if tied.is_some() {
                // Its key's coming up is no longer about this note.
                keys.down &= !(1 << from);
                keys.forget(from);
            }
            keys.sounding &= !(1 << from);
            keys.caught &= !(1 << from);
        }

        // In mono mode what a pedal holds has to go too.
        let ends = if mono && !drums {
            keys.sounding
        } else {
            keys.sounding & bit
        };
        keys.sounding = keys.sounding & !ends | bit;
        keys.down |= bit;
        for key in keys_in(ends) {
            sink(off(channel, key));
        }
        if let Some(from) = from {
            sink(KeyEvent::Slide {
                channel,
                from,
                to: key,
                velocity,
                glide: named.is_some() || portamento,
            });
            return;
        }
        if drums {
            for key in gm::silenced_by(key) {
                keys.sounding &= !(1 << key);
                sink(KeyEvent::Cut { channel, key });
            }
        }
        sink(KeyEvent::On {
            channel,
            key,
            velocity,
            glide_from: named.or(last).filter(|from| *from != key),
        });
    }

    fn lift(&mut self, channel: u8, key: u8, velocity: u8, sink: &mut impl FnMut(KeyEvent)) {
        let Channel {
            drums,
            mono,
            portamento,
            ..
        } = self.channels[channel];
        let held = self.is_held(channel, key);
        let keys = self.keys_mut(channel);
        let bit = 1u128 << key;
        if keys.down & bit == 0 {
            return;
        }
        keys.down &= !bit;
        keys.forget(key);
        if keys.sounding & bit == 0 {
            return;
        }
        // In mono mode, the key to go back to: the latest that is still down.
        let back = keys.order[..keys.order_len]
            .last()
            .copied()
            .filter(|back| mono && !drums && keys.sounding & (1 << back) == 0);
        if let Some(back) = back {
            keys.sounding = keys.sounding & !bit | 1 << back;
            keys.last = Some(back);
            let velocity = keys.velocity;
            sink(KeyEvent::Slide {
                channel,
                from: key,
                to: back,
                velocity,
                glide: portamento,
            });
        } else if held {
            sink(KeyEvent::Held { channel, key });
        } else {
            keys.sounding &= !bit;
            sink(KeyEvent::Off {
                channel,
                key,
                velocity,
            });
        }
    }

    /// Ends the notes whose key is up and that no pedal holds any more.
    fn let_go_unheld(&mut self, channel: u8, sink: &mut impl FnMut(KeyEvent)) {
        if self.channels[channel].sustained() {
            return;
        }
        let keys = self.keys_mut(channel);
        let ends = keys.sounding & !keys.down & !keys.caught;
        keys.sounding &= !ends;
        for key in keys_in(ends) {
            sink(off(channel, key));
        }
    }

    /// All notes off: every key comes up. Notes a pedal holds go on.
    fn lift_all(&mut self, channel: u8, sink: &mut impl FnMut(KeyEvent)) {
        let sustained = self.channels[channel].sustained();
        let keys = self.keys_mut(channel);
        let lifted = keys.sounding & keys.down;
        let held = if sustained { lifted } else { keys.caught };
        keys.down = 0;
        keys.order_len = 0;
        keys.sounding &= !(lifted & !held);
        for key in keys_in(lifted) {
            if held & (1 << key) != 0 {
                sink(KeyEvent::Held { channel, key });
            } else {
                sink(off(channel, key));
            }
        }
    }

    /// Lets every note go, held by a pedal or not.
    fn release_all(&mut self, channel: u8, sink: &mut impl FnMut(KeyEvent)) {
        let keys = self.keys_mut(channel);
        let ends = std::mem::take(&mut keys.sounding);
        keys.down = 0;
        keys.caught = 0;
        keys.order_len = 0;
        for key in keys_in(ends) {
            sink(off(channel, key));
        }
    }

    fn silence(&mut self, channel: u8, sink: &mut impl FnMut(KeyEvent)) {
        let keys = self.keys_mut(channel);
        keys.down = 0;
        keys.sounding = 0;
        keys.caught = 0;
        keys.order_len = 0;
        sink(KeyEvent::Silence { channel });
    }

    fn silence_all(&mut self, mut sink: impl FnMut(KeyEvent)) {
        self.keys = Keys::default();
        for channel in 0..CHANNELS as u8 {
            sink(KeyEvent::Silence { channel });
        }
    }
}

fn off(channel: u8, key: u8) -> KeyEvent {
    KeyEvent::Off {
        channel,
        key,
        velocity: DEFAULT_RELEASE,
    }
}
