//! Builders the tests share.
#![allow(dead_code)]

use cubed_midi::message::cc;
use cubed_midi::{Event, KeyEvent, Message, Receiver, Sequencer};

/// A file from its header fields and its tracks' event bytes.
pub fn smf(format: u16, division: u16, tracks: &[&[u8]]) -> Vec<u8> {
    let mut bytes = header(format, tracks.len() as u16, division);
    for track in tracks {
        bytes.extend(chunk(b"MTrk", track));
    }
    bytes
}

pub fn header(format: u16, tracks: u16, division: u16) -> Vec<u8> {
    let fields = [format, tracks, division].map(u16::to_be_bytes).concat();
    chunk(b"MThd", &fields)
}

pub fn chunk(id: &[u8; 4], data: &[u8]) -> Vec<u8> {
    chunk_claiming(id, data.len() as u32, data)
}

/// A chunk whose length field says `length`, whatever is in it.
pub fn chunk_claiming(id: &[u8; 4], length: u32, data: &[u8]) -> Vec<u8> {
    [&id[..], &length.to_be_bytes(), data].concat()
}

pub fn on(channel: u8, key: u8, velocity: u8) -> Message {
    Message::NoteOn {
        channel,
        key,
        velocity,
    }
}

pub fn off(channel: u8, key: u8) -> Message {
    Message::NoteOff {
        channel,
        key,
        velocity: 64,
    }
}

pub fn control(channel: u8, controller: u8, value: u8) -> Message {
    Message::ControlChange {
        channel,
        controller,
        value,
    }
}

pub fn program(channel: u8, program: u8) -> Message {
    Message::ProgramChange { channel, program }
}

pub fn bend(channel: u8, value: i16) -> Message {
    Message::PitchBend { channel, value }
}

/// The messages that set a registered parameter.
pub fn rpn(channel: u8, lsb: u8, msb_value: u8, lsb_value: u8) -> [Message; 4] {
    [
        control(channel, cc::RPN_MSB, 0),
        control(channel, cc::RPN_LSB, lsb),
        control(channel, cc::DATA_MSB, msb_value),
        control(channel, cc::DATA_LSB, lsb_value),
    ]
}

/// What a sequencer handed out, in a form that outlives the block.
#[derive(Clone, Debug, PartialEq)]
pub enum Heard {
    Message(Message),
    SysEx(Vec<u8>),
    Release(u16),
    Jump { cut: bool },
}

impl Heard {
    pub fn new(event: Event<'_>) -> Heard {
        match event {
            Event::Message(message) => Heard::Message(message),
            Event::SysEx(data) => Heard::SysEx(data.to_vec()),
            Event::Release { channels } => Heard::Release(channels),
            Event::Jump { cut, .. } => Heard::Jump { cut },
        }
    }
}

/// Plays `frames` frames in blocks of the sizes given, round and round; the
/// events with their frames counted from the start of the call.
pub fn play(sequencer: &mut Sequencer, frames: usize, blocks: &[usize]) -> Vec<(usize, Heard)> {
    let mut heard = Vec::new();
    let mut at = 0;
    for block in blocks.iter().cycle() {
        if at == frames {
            break;
        }
        let block = (*block).min(frames - at);
        sequencer.advance(block, |frame, event| {
            assert!(frame < block, "frame {frame} is outside a block of {block}");
            heard.push((at + frame, Heard::new(event)));
        });
        at += block;
    }
    heard
}

/// The messages among what was heard.
pub fn messages(heard: &[(usize, Heard)]) -> Vec<(usize, Message)> {
    heard
        .iter()
        .filter_map(|(frame, event)| match event {
            Heard::Message(message) => Some((*frame, *message)),
            _ => None,
        })
        .collect()
}

/// The key events a receiver makes of some messages.
pub fn keys(receiver: &mut Receiver, messages: &[Message]) -> Vec<KeyEvent> {
    let mut out = Vec::new();
    for message in messages {
        receiver.message(*message, |event| out.push(event));
    }
    out
}

/// A small deterministic random number generator (splitmix64).
pub struct Random(pub u64);

impl Random {
    pub fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// A number below `n`.
    pub fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
}

/// A song of `tracks` tracks with everything a channel's state can depend on:
/// tempo changes, controllers, parameters, resets, drum parts, and notes that
/// overlap.
pub fn random_song(seed: u64, tracks: usize, events: usize) -> cubed_midi::MidiFile {
    use cubed_midi::{EventKind, Meta, MidiFile, Track};
    let mut random = Random(seed);
    let mut all = Vec::new();
    for _ in 0..tracks {
        let mut track = Track::new();
        let mut tick = 0;
        for _ in 0..events {
            tick += [0, 0, 1, 7, 60, 120][random.below(6)];
            let channel = random.below(16) as u8;
            let (a, b) = (random.below(128) as u8, random.below(128) as u8);
            let kind: EventKind = match random.below(16) {
                0..=5 => {
                    track.note(
                        tick,
                        [0, 1, 30, 240][random.below(4)],
                        channel,
                        48 + a % 24,
                        b.max(1),
                    );
                    continue;
                }
                6..=8 => {
                    // The controllers that do something, and any other.
                    let known = [
                        0, 1, 5, 7, 10, 11, 32, 64, 65, 66, 67, 71, 74, 84, 91, 93, 120, 121, 123,
                        126, 127, a,
                    ];
                    control(channel, known[random.below(known.len())], b).into()
                }
                9 | 10 => {
                    for message in rpn(channel, a % 7, b, a) {
                        track.add(tick, message);
                    }
                    control(channel, 96 + a % 6, b).into()
                }
                11 => program(channel, a).into(),
                12 => bend(channel, ((a as i16) << 7 | b as i16) - 8192).into(),
                13 => Message::ChannelPressure {
                    channel,
                    pressure: a,
                }
                .into(),
                14 => Meta::Tempo(100_000 + random.below(900_000) as u32).into(),
                _ => EventKind::SysEx(match random.below(7) {
                    0 => vec![0x7E, 0x7F, 9, 1],
                    1 => vec![0x7E, 0x7F, 9, 3],
                    2 => vec![0x41, 0x10, 0x42, 0x12, 0x40, 0, 0x7F, 0, 0x41],
                    3 => vec![0x43, 0x10, 0x4C, 0, 0, 0x7E, 0],
                    4 => vec![0x7F, 0x7F, 4, 1, 0, a],
                    5 => vec![0x43, 0x10, 0x4C, 8, channel, 7, b % 3],
                    _ => vec![0x7F, 0x7F, 4, 3, a, b],
                }),
            };
            track.add(tick, kind);
        }
        all.push(track);
    }
    MidiFile::parallel(480, all)
}
