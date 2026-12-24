//! One MIDI message, its bytes, and the parser for a live stream of them.

use std::ops::Deref;

/// Controller numbers this crate gives a meaning to (the second byte of a
/// control change).
pub mod cc {
    pub const BANK_MSB: u8 = 0;
    pub const MODULATION: u8 = 1;
    pub const BREATH: u8 = 2;
    pub const PORTAMENTO_TIME: u8 = 5;
    pub const DATA_MSB: u8 = 6;
    pub const VOLUME: u8 = 7;
    pub const PAN: u8 = 10;
    pub const EXPRESSION: u8 = 11;
    pub const BANK_LSB: u8 = 32;
    pub const DATA_LSB: u8 = 38;
    pub const SUSTAIN: u8 = 64;
    pub const PORTAMENTO: u8 = 65;
    pub const SOSTENUTO: u8 = 66;
    pub const SOFT: u8 = 67;
    pub const RESONANCE: u8 = 71;
    pub const RELEASE: u8 = 72;
    pub const ATTACK: u8 = 73;
    pub const CUTOFF: u8 = 74;
    pub const DECAY: u8 = 75;
    pub const VIBRATO_RATE: u8 = 76;
    pub const VIBRATO_DEPTH: u8 = 77;
    pub const VIBRATO_DELAY: u8 = 78;
    pub const PORTAMENTO_CONTROL: u8 = 84;
    pub const REVERB: u8 = 91;
    pub const CHORUS: u8 = 93;
    pub const DELAY: u8 = 94;
    pub const DATA_INCREMENT: u8 = 96;
    pub const DATA_DECREMENT: u8 = 97;
    pub const NRPN_LSB: u8 = 98;
    pub const NRPN_MSB: u8 = 99;
    pub const RPN_LSB: u8 = 100;
    pub const RPN_MSB: u8 = 101;
    /// Where RPG Maker's songs loop back to.
    pub const RPG_MAKER_LOOP: u8 = 111;
    pub const ALL_SOUND_OFF: u8 = 120;
    pub const RESET_CONTROLLERS: u8 = 121;
    pub const ALL_NOTES_OFF: u8 = 123;
    pub const OMNI_OFF: u8 = 124;
    pub const OMNI_ON: u8 = 125;
    pub const MONO: u8 = 126;
    pub const POLY: u8 = 127;
}

/// The velocity a note-off has when nothing says how fast the key came up.
pub const DEFAULT_RELEASE: u8 = 64;

/// A MIDI message: the channel messages, and the system realtime ones.
///
/// System exclusives are byte strings of any length and travel beside this
/// type ([`Parsed::SysEx`]). The system common messages (time code, song
/// position, song select, tune request) mean nothing to a synth and have no
/// variant; the parsers step over them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Message {
    NoteOff {
        channel: u8,
        key: u8,
        velocity: u8,
    },
    /// A velocity of 0 means note-off (see [`plain`](Self::plain)).
    NoteOn {
        channel: u8,
        key: u8,
        velocity: u8,
    },
    /// Aftertouch of one key.
    PolyPressure {
        channel: u8,
        key: u8,
        pressure: u8,
    },
    /// `controller` is one of [`cc`], or any other number to 127.
    ControlChange {
        channel: u8,
        controller: u8,
        value: u8,
    },
    ProgramChange {
        channel: u8,
        program: u8,
    },
    /// Aftertouch of the whole channel.
    ChannelPressure {
        channel: u8,
        pressure: u8,
    },
    /// The wheel, -8192 to 8191 with 0 at rest.
    PitchBend {
        channel: u8,
        value: i16,
    },
    /// Twenty-four of these make a quarter note.
    Clock,
    Start,
    Continue,
    Stop,
    /// "Still connected": sent every 300 ms by some keyboards.
    ActiveSensing,
    /// Back to the power-on state.
    Reset,
}

impl Message {
    /// The message with this status byte and these data bytes; a data byte the
    /// message does not have is ignored, and so is the top bit of one it has.
    /// `None` for a status that is not one of [`Message`]'s.
    pub fn from_parts(status: u8, data1: u8, data2: u8) -> Option<Message> {
        let channel = status & 0x0F;
        let (a, b) = (data1 & 0x7F, data2 & 0x7F);
        Some(match status {
            0x80..=0x8F => Message::NoteOff {
                channel,
                key: a,
                velocity: b,
            },
            0x90..=0x9F => Message::NoteOn {
                channel,
                key: a,
                velocity: b,
            },
            0xA0..=0xAF => Message::PolyPressure {
                channel,
                key: a,
                pressure: b,
            },
            0xB0..=0xBF => Message::ControlChange {
                channel,
                controller: a,
                value: b,
            },
            0xC0..=0xCF => Message::ProgramChange {
                channel,
                program: a,
            },
            0xD0..=0xDF => Message::ChannelPressure {
                channel,
                pressure: a,
            },
            0xE0..=0xEF => Message::PitchBend {
                channel,
                value: (((b as i16) << 7) | a as i16) - 8192,
            },
            0xF8 => Message::Clock,
            0xFA => Message::Start,
            0xFB => Message::Continue,
            0xFC => Message::Stop,
            0xFE => Message::ActiveSensing,
            0xFF => Message::Reset,
            _ => return None,
        })
    }

    /// The message at the start of `bytes`, status byte first, and how many
    /// bytes it took. `None` when there is none, or not all of it.
    pub fn decode(bytes: &[u8]) -> Option<(Message, usize)> {
        let status = *bytes.first()?;
        let need = data_bytes(status);
        let data = bytes.get(1..1 + need)?;
        if data.iter().any(|b| *b >= 0x80) {
            return None;
        }
        let at = |i: usize| data.get(i).copied().unwrap_or(0);
        Message::from_parts(status, at(0), at(1)).map(|m| (m, 1 + need))
    }

    /// The message's bytes, status byte first. Values too large for their
    /// field lose their high bits; a pitch bend is clamped.
    pub fn encode(self) -> Encoded {
        let three = |status: u8, channel: u8, a: u8, b: u8| Encoded {
            bytes: [status | (channel & 0x0F), a & 0x7F, b & 0x7F],
            len: 3,
        };
        let two = |status: u8, channel: u8, a: u8| Encoded {
            bytes: [status | (channel & 0x0F), a & 0x7F, 0],
            len: 2,
        };
        let one = |status: u8| Encoded {
            bytes: [status, 0, 0],
            len: 1,
        };
        match self {
            Message::NoteOff {
                channel,
                key,
                velocity,
            } => three(0x80, channel, key, velocity),
            Message::NoteOn {
                channel,
                key,
                velocity,
            } => three(0x90, channel, key, velocity),
            Message::PolyPressure {
                channel,
                key,
                pressure,
            } => three(0xA0, channel, key, pressure),
            Message::ControlChange {
                channel,
                controller,
                value,
            } => three(0xB0, channel, controller, value),
            Message::ProgramChange { channel, program } => two(0xC0, channel, program),
            Message::ChannelPressure { channel, pressure } => two(0xD0, channel, pressure),
            Message::PitchBend { channel, value } => {
                let raw = (value.clamp(-8192, 8191) + 8192) as u16;
                three(0xE0, channel, (raw & 0x7F) as u8, (raw >> 7) as u8)
            }
            Message::Clock => one(0xF8),
            Message::Start => one(0xFA),
            Message::Continue => one(0xFB),
            Message::Stop => one(0xFC),
            Message::ActiveSensing => one(0xFE),
            Message::Reset => one(0xFF),
        }
    }

    /// The channel (0-15) of a channel message.
    pub fn channel(self) -> Option<u8> {
        match self {
            Message::NoteOff { channel, .. }
            | Message::NoteOn { channel, .. }
            | Message::PolyPressure { channel, .. }
            | Message::ControlChange { channel, .. }
            | Message::ProgramChange { channel, .. }
            | Message::ChannelPressure { channel, .. }
            | Message::PitchBend { channel, .. } => Some(channel),
            _ => None,
        }
    }

    /// The same message on another channel (a system message is unchanged).
    pub fn on_channel(mut self, to: u8) -> Message {
        match &mut self {
            Message::NoteOff { channel, .. }
            | Message::NoteOn { channel, .. }
            | Message::PolyPressure { channel, .. }
            | Message::ControlChange { channel, .. }
            | Message::ProgramChange { channel, .. }
            | Message::ChannelPressure { channel, .. }
            | Message::PitchBend { channel, .. } => *channel = to,
            _ => {}
        }
        self
    }

    /// The message with a note-on of velocity 0 written as the note-off it
    /// means (senders use it because it keeps the running status going).
    pub fn plain(self) -> Message {
        match self {
            Message::NoteOn {
                channel,
                key,
                velocity: 0,
            } => Message::NoteOff {
                channel,
                key,
                velocity: DEFAULT_RELEASE,
            },
            other => other,
        }
    }
}

/// How many data bytes follow a status byte (0 for a system exclusive, which
/// runs to its end byte).
pub(crate) fn data_bytes(status: u8) -> usize {
    match status {
        0x80..=0xBF | 0xE0..=0xEF | 0xF2 => 2,
        0xC0..=0xDF | 0xF1 | 0xF3 => 1,
        _ => 0,
    }
}

/// A message's one to three bytes; it derefs to the slice of them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Encoded {
    bytes: [u8; 3],
    len: u8,
}

impl Deref for Encoded {
    type Target = [u8];

    fn deref(&self) -> &[u8] {
        &self.bytes[..self.len as usize]
    }
}

/// What a [`StreamParser`] found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Parsed<'a> {
    Message(Message),
    /// A complete system exclusive: the bytes between its `F0` and its `F7`.
    SysEx(&'a [u8]),
}

/// Finds the messages in a live MIDI stream, one byte at a time, and allocates
/// nothing: a system exclusive is gathered in the parser's own `SYSEX` bytes.
///
/// It takes a stream as cables deliver it. A status byte may be left out when
/// it repeats (running status), a realtime byte may stand anywhere, inside
/// another message too, and data bytes that belong to nothing (the cable was
/// plugged in halfway through a message) are passed over. A system exclusive
/// longer than the buffer is skipped whole, and one cut off by another status
/// byte is dropped: half a message is not worth acting on.
#[derive(Clone, Debug)]
pub struct StreamParser<const SYSEX: usize = 1024> {
    /// The status the next data bytes belong to; 0 for none.
    status: u8,
    first: u8,
    /// `first` is there and the second data byte is waited for.
    half: bool,
    in_sysex: bool,
    /// Bytes of the system exclusive so far, those that did not fit included.
    length: usize,
    buffer: [u8; SYSEX],
}

impl<const SYSEX: usize> Default for StreamParser<SYSEX> {
    fn default() -> Self {
        StreamParser {
            status: 0,
            first: 0,
            half: false,
            in_sysex: false,
            length: 0,
            buffer: [0; SYSEX],
        }
    }
}

impl StreamParser {
    /// A parser that takes system exclusives of up to 1024 bytes. For another
    /// size, `StreamParser::<N>::default()`.
    pub fn new() -> StreamParser {
        StreamParser::default()
    }
}

impl<const SYSEX: usize> StreamParser<SYSEX> {
    /// Takes the next byte; returns the message it completes, if it does.
    pub fn push(&mut self, byte: u8) -> Option<Parsed<'_>> {
        match byte {
            0xF8..=0xFF => Message::from_parts(byte, 0, 0).map(Parsed::Message),
            0x80..=0xF7 => {
                let complete = byte == 0xF7 && self.in_sysex && self.length <= SYSEX;
                self.in_sysex = byte == 0xF0;
                self.half = false;
                // A system message ends the running status, and those without
                // data bytes have nothing more to wait for.
                self.status = if data_bytes(byte) > 0 { byte } else { 0 };
                if complete {
                    return Some(Parsed::SysEx(&self.buffer[..self.length]));
                }
                if self.in_sysex {
                    self.length = 0;
                }
                None
            }
            _ if self.in_sysex => {
                if let Some(slot) = self.buffer.get_mut(self.length) {
                    *slot = byte;
                }
                self.length = self.length.saturating_add(1);
                None
            }
            _ if self.status == 0 => None,
            _ if data_bytes(self.status) == 2 && !self.half => {
                self.first = byte;
                self.half = true;
                None
            }
            _ => {
                let status = self.status;
                let (a, b) = if self.half {
                    (self.first, byte)
                } else {
                    (byte, 0)
                };
                self.half = false;
                if status >= 0xF0 {
                    self.status = 0;
                }
                Message::from_parts(status, a, b).map(Parsed::Message)
            }
        }
    }

    /// Forgets what it was in the middle of (the port was closed or changed).
    pub fn reset(&mut self) {
        self.status = 0;
        self.half = false;
        self.in_sysex = false;
    }
}
