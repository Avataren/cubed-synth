//! Builds a [`Sequence`] from a file's tracks.

use std::collections::BTreeMap;
use std::ops::Range;

use super::{
    BarMap, LoopRegion, PatchUse, Sequence, SequenceEvent, SequenceEventKind, SequenceText,
    TempoMap,
};
use crate::channel::{Channels, CHANNELS, DRUM_CHANNEL};
use crate::file::{decode_text, EventKind, Format, Meta, MidiFile, TextKind, DEFAULT_TEMPO};
use crate::message::{cc, Message, Parsed, StreamParser};

/// An event on its way into the sequence.
#[derive(Clone, Copy)]
struct Item {
    tick: u64,
    port: u8,
    kind: SequenceEventKind,
}

pub(super) fn merge(file: &MidiFile, tracks: Range<usize>) -> Sequence {
    let mut gathered = Gathered::default();
    let mut end = 0;
    for index in tracks.clone() {
        let track = &file.tracks[index];
        let start = if file.format == Format::Sequential {
            // Each of these is a piece of its own, and begins like one.
            gathered.tempos.push((end, DEFAULT_TEMPO));
            gathered.signatures.push((end, 4, 2));
            end
        } else {
            0
        };
        let mut port = 0;
        for event in &track.events {
            let tick = start.saturating_add(event.tick);
            gathered.event(tick, index, &mut port, &event.kind);
            end = end.max(tick);
        }
        end = end.max(start.saturating_add(track.end));
    }

    let Gathered {
        mut items,
        sysex,
        tempos,
        signatures,
        mut texts,
    } = gathered;
    let tempo = TempoMap::new(file.division, &tempos);
    let bars = BarMap::new(tempo.ticks_per_quarter(), &signatures);
    share_channels(&mut items);
    items.sort_by_key(|item| item.tick);
    let items = drop_overlapped_ends(order_ticks(&items));
    let events: Vec<SequenceEvent> = items
        .iter()
        .map(|item| SequenceEvent {
            tick: item.tick,
            seconds: tempo.seconds_at(item.tick),
            kind: item.kind,
        })
        .collect();

    texts.sort_by_key(|text| text.tick);
    for text in &mut texts {
        text.seconds = tempo.seconds_at(text.tick);
    }
    let title = texts
        .iter()
        .find(|t| t.kind == TextKind::TrackName && t.track == tracks.start)
        .map(|t| t.text.trim().to_owned())
        .filter(|title| !title.is_empty());
    let mut sequence = Sequence {
        loop_points: loop_points(&events, &texts, end),
        events,
        sysex,
        tempo,
        bars,
        end,
        title,
        texts,
        patches: Vec::new(),
    };
    sequence.patches = patches(&sequence);
    sequence
}

/// What the tracks' events come apart into.
#[derive(Default)]
struct Gathered {
    items: Vec<Item>,
    sysex: Vec<u8>,
    tempos: Vec<(u64, u32)>,
    signatures: Vec<(u64, u8, u8)>,
    texts: Vec<SequenceText>,
}

impl Gathered {
    fn event(&mut self, tick: u64, track: usize, port: &mut u8, kind: &EventKind) {
        match kind {
            EventKind::Message(message) => self.message(tick, *port, *message),
            // Some files have several in one event.
            EventKind::SysEx(data) => {
                for part in data.split(|b| *b == 0xF7) {
                    self.exclusive(tick, *port, part.strip_prefix(&[0xF0]).unwrap_or(part));
                }
            }
            // Bytes to send as they are, so what a synth would find in them.
            EventKind::Escape(data) => {
                let mut parser = StreamParser::new();
                for byte in data {
                    match parser.push(*byte) {
                        Some(Parsed::Message(message)) => self.message(tick, *port, message),
                        Some(Parsed::SysEx(data)) => self.exclusive(tick, *port, data),
                        None => {}
                    }
                }
            }
            EventKind::Meta(Meta::Port(number)) => *port = *number,
            EventKind::Meta(Meta::Tempo(tempo)) => self.tempos.push((tick, *tempo)),
            EventKind::Meta(Meta::TimeSignature {
                numerator,
                denominator_power,
                ..
            }) => self.signatures.push((tick, *numerator, *denominator_power)),
            EventKind::Meta(Meta::Text(kind, text)) => self.texts.push(SequenceText {
                tick,
                seconds: 0.0,
                track,
                kind: *kind,
                text: decode_text(text),
            }),
            EventKind::Meta(_) => {}
        }
    }

    /// Channel messages only: a clock or a reset is for the machine the file
    /// was recorded from.
    fn message(&mut self, tick: u64, port: u8, message: Message) {
        if let Some(channel) = message.channel() {
            self.items.push(Item {
                tick,
                port,
                kind: SequenceEventKind::Message(message.on_channel(channel & 0x0F).plain()),
            });
        }
    }

    fn exclusive(&mut self, tick: u64, port: u8, data: &[u8]) {
        let (Ok(start), Ok(length)) = (u32::try_from(self.sysex.len()), u32::try_from(data.len()))
        else {
            return;
        };
        if length > 0 {
            self.sysex.extend_from_slice(data);
            self.items.push(Item {
                tick,
                port,
                kind: SequenceEventKind::SysEx { start, length },
            });
        }
    }
}

/// Puts the channels of all ports on the 16 there are. The first port keeps
/// its channels. A channel of another port that has notes and a program of its
/// own, and shares its number with an earlier port's notes, moves to a number
/// no port uses while there is one.
fn share_channels(items: &mut [Item]) {
    if items.windows(2).all(|pair| pair[0].port == pair[1].port) {
        return;
    }
    // By port and channel: whether it has notes, and a program.
    let mut parts: BTreeMap<(u8, u8), (bool, bool)> = BTreeMap::new();
    for item in items.iter() {
        if let SequenceEventKind::Message(message) = item.kind {
            let Some(channel) = message.channel() else {
                continue;
            };
            let part = parts.entry((item.port, channel)).or_default();
            part.0 |= matches!(message, Message::NoteOn { .. });
            part.1 |= matches!(message, Message::ProgramChange { .. });
        }
    }
    let mut wanted = 0u16;
    for ((_, channel), (notes, _)) in &parts {
        if *notes {
            wanted |= 1 << channel;
        }
    }
    let mut taken = 1u16 << DRUM_CHANNEL;
    let mut moves: BTreeMap<(u8, u8), u8> = BTreeMap::new();
    for ((port, channel), (notes, program)) in &parts {
        if *notes && *program && *channel != DRUM_CHANNEL && taken & (1 << channel) != 0 {
            let free = (0..CHANNELS as u8).find(|c| (wanted | taken) & (1 << c) == 0);
            if let Some(free) = free {
                moves.insert((*port, *channel), free);
                taken |= 1 << free;
            }
        } else if *notes {
            taken |= 1 << channel;
        }
    }
    for item in items {
        if let SequenceEventKind::Message(message) = &mut item.kind {
            let to = message.channel().and_then(|c| moves.get(&(item.port, c)));
            if let Some(to) = to {
                *message = message.on_channel(*to);
            }
        }
    }
}

/// The keys of all channels, each with a `T`.
struct PerKey<T>(Vec<T>);

impl<T: Clone + Default> PerKey<T> {
    fn new() -> PerKey<T> {
        PerKey(vec![T::default(); CHANNELS * 128])
    }

    fn at(&mut self, channel: u8, key: u8) -> &mut T {
        &mut self.0[(channel as usize & 0x0F) * 128 + (key as usize & 0x7F)]
    }
}

/// Puts the events of each tick in the order [`Sequence`] describes. `items`
/// are in tick order.
fn order_ticks(items: &[Item]) -> Vec<Item> {
    let mut out = Vec::with_capacity(items.len());
    let mut later = Vec::new();
    // The notes of each key that have started and not ended.
    let mut open = PerKey::<u32>::new();
    let mut rest = items;
    while let Some(first) = rest.first() {
        let (tick, after) = rest.split_at(rest.partition_point(|item| item.tick == first.tick));
        rest = after;
        for item in tick {
            let waits = match item.kind {
                SequenceEventKind::Message(message) => match message {
                    Message::NoteOn { .. } | Message::PolyPressure { .. } => true,
                    // The end of a note from before this tick goes first; the
                    // end of one that starts in it (no length at all) stays
                    // behind its start.
                    Message::NoteOff { channel, key, .. } => {
                        let open = open.at(channel, key);
                        let of_this_tick = *open == 0;
                        *open = open.saturating_sub(1);
                        of_this_tick
                    }
                    Message::ControlChange { controller, .. } => {
                        matches!(controller, cc::SOSTENUTO | cc::PORTAMENTO_CONTROL)
                    }
                    _ => false,
                },
                SequenceEventKind::SysEx { .. } => false,
            };
            if waits {
                later.push(*item);
            } else {
                out.push(*item);
            }
        }
        for item in &later {
            match item.kind {
                SequenceEventKind::Message(Message::NoteOn { channel, key, .. }) => {
                    *open.at(channel, key) += 1;
                }
                SequenceEventKind::Message(Message::NoteOff { channel, key, .. }) => {
                    let open = open.at(channel, key);
                    *open = open.saturating_sub(1);
                }
                _ => {}
            }
        }
        out.append(&mut later);
    }
    out
}

/// Leaves out the note-offs that end a note whose key has been struck again
/// since. Only one with another note-off right behind it goes, so a file that
/// forgot one does not get a note that hangs.
fn drop_overlapped_ends(mut items: Vec<Item>) -> Vec<Item> {
    // From the back: whether the next note event of the key is a note-off.
    let mut ends_next = PerKey::<bool>::new();
    let mut another_end = vec![false; items.len()];
    for (item, another_end) in items.iter().zip(&mut another_end).rev() {
        match item.kind {
            SequenceEventKind::Message(Message::NoteOn { channel, key, .. }) => {
                *ends_next.at(channel, key) = false;
            }
            SequenceEventKind::Message(Message::NoteOff { channel, key, .. }) => {
                *another_end = std::mem::replace(ends_next.at(channel, key), true);
            }
            _ => {}
        }
    }
    let mut open = PerKey::<u32>::new();
    let mut another_end = another_end.into_iter();
    items.retain(|item| {
        let another_end = another_end.next().unwrap_or(false);
        match item.kind {
            SequenceEventKind::Message(Message::NoteOn { channel, key, .. }) => {
                *open.at(channel, key) += 1;
                true
            }
            SequenceEventKind::Message(Message::NoteOff { channel, key, .. }) => {
                let open = open.at(channel, key);
                let overlapped = *open >= 2;
                *open = open.saturating_sub(1);
                !(overlapped && another_end)
            }
            _ => true,
        }
    });
    items
}

fn loop_points(events: &[SequenceEvent], texts: &[SequenceText], end: u64) -> Option<LoopRegion> {
    let marker = |name: &str| {
        texts
            .iter()
            .filter(|t| {
                matches!(
                    t.kind,
                    TextKind::Marker | TextKind::CuePoint | TextKind::Text
                )
            })
            .find(|t| t.text.trim().eq_ignore_ascii_case(name))
            .map(|t| t.tick)
    };
    let rpg_maker = || {
        events
            .iter()
            .find(|event| {
                matches!(
                    event.kind,
                    SequenceEventKind::Message(Message::ControlChange {
                        controller: cc::RPG_MAKER_LOOP,
                        ..
                    })
                )
            })
            .map(|event| event.tick)
    };
    let (start, stop) = (marker("loopStart"), marker("loopEnd"));
    let start = match (start, stop) {
        (Some(start), _) => start,
        (None, Some(_)) => 0,
        (None, None) => rpg_maker()?,
    };
    // An end before the start is no end.
    let stop = stop.filter(|stop| *stop > start).unwrap_or(end);
    (start < stop).then_some(LoopRegion { start, end: stop })
}

fn patches(sequence: &Sequence) -> Vec<PatchUse> {
    let mut channels = Channels::default();
    let mut found: BTreeMap<(bool, u8, u8, u8), (u16, u128)> = BTreeMap::new();
    for (_, event) in sequence.events() {
        match event {
            super::Event::Message(Message::NoteOn { channel, key, .. }) => {
                let c = &channels[channel];
                let patch = (c.drums, c.bank_msb, c.bank_lsb, c.program);
                let used = found.entry(patch).or_default();
                used.0 |= 1 << channel;
                used.1 |= 1 << key;
            }
            super::Event::Message(message) => channels.message(message),
            super::Event::SysEx(data) => {
                channels.sysex(data);
            }
            _ => {}
        }
    }
    found
        .into_iter()
        .map(
            |((drums, bank_msb, bank_lsb, program), (channels, keys))| PatchUse {
                drums,
                bank_msb,
                bank_lsb,
                program,
                channels,
                keys,
            },
        )
        .collect()
}
