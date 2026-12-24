//! The writer.

use super::{Division, EventKind, Format, Meta, MidiFile, Track, TrackEvent, DEFAULT_TEMPO};

/// The largest number a file can hold in one of its variable-length fields.
const LARGEST: u64 = 0x0FFF_FFFF;

impl MidiFile {
    /// The file's bytes. Reading them gives the same file back.
    ///
    /// The exceptions are models no file can hold: events out of time order
    /// are sorted, a track's end before its last event moves there, a format 0
    /// file of several tracks is written as format 1, a gap of more than 2^28
    /// ticks gets empty text events to bridge it, and numbers too large for
    /// their field (a key of 200, 40 000 ticks to the quarter) are cut to it.
    pub fn write(&self) -> Vec<u8> {
        let format = match self.format {
            Format::Single if self.tracks.len() > 1 => 1u16,
            Format::Single => 0,
            Format::Parallel => 1,
            Format::Sequential => 2,
        };
        let division = match self.division {
            Division::TicksPerQuarter(ticks) => ticks.min(0x7FFF),
            Division::Smpte {
                frames_per_second,
                ticks_per_frame,
            } => (256 - frames_per_second.clamp(1, 128) as u16) << 8 | ticks_per_frame as u16,
        };
        let mut out = Vec::new();
        out.extend_from_slice(b"MThd");
        out.extend_from_slice(&6u32.to_be_bytes());
        out.extend_from_slice(&format.to_be_bytes());
        out.extend_from_slice(&(self.tracks.len().min(0xFFFF) as u16).to_be_bytes());
        out.extend_from_slice(&division.to_be_bytes());
        for track in &self.tracks {
            out.extend_from_slice(b"MTrk");
            let length_at = out.len();
            out.extend_from_slice(&[0; 4]);
            write_track(&mut out, track);
            let length = (out.len() - length_at - 4) as u32;
            out[length_at..length_at + 4].copy_from_slice(&length.to_be_bytes());
        }
        out
    }

    /// The same music as a format 0 file, for a player that takes no other:
    /// all tracks in one, those of a format 2 file one after another.
    ///
    /// Events that speak about the track they are in (its port, its channel
    /// prefix, the names of all tracks but the first) are left out.
    pub fn to_single(&self) -> MidiFile {
        let sequential = self.format == Format::Sequential;
        let mut merged = Track::new();
        for (index, track) in self.tracks.iter().enumerate() {
            let start = if sequential { merged.end } else { 0 };
            if sequential && index > 0 {
                merged.events.push(TrackEvent {
                    tick: start,
                    kind: Meta::Tempo(DEFAULT_TEMPO).into(),
                });
            }
            for event in &track.events {
                let of_the_track = match &event.kind {
                    EventKind::Meta(Meta::Port(_) | Meta::ChannelPrefix(_)) => true,
                    EventKind::Meta(Meta::Text(super::TextKind::TrackName, _)) => index > 0,
                    _ => false,
                };
                if !of_the_track {
                    merged.events.push(TrackEvent {
                        tick: start + event.tick,
                        kind: event.kind.clone(),
                    });
                }
            }
            merged.end = merged.end.max(start + track.end);
        }
        merged.events.sort_by_key(|event| event.tick);
        MidiFile {
            format: Format::Single,
            division: self.division,
            tracks: vec![merged],
        }
    }
}

fn write_track(out: &mut Vec<u8>, track: &Track) {
    let mut events: Vec<&TrackEvent> = track.events.iter().collect();
    // Stable, so events of one tick keep their order.
    events.sort_by_key(|event| event.tick);
    let mut now = 0;
    let mut running = 0;
    for event in events {
        // An end-of-track in the middle would hide what comes after it.
        if matches!(event.kind, EventKind::Meta(Meta::Other(0x2F, _))) {
            continue;
        }
        write_gap(out, &mut now, event.tick, &mut running);
        write_event(out, &event.kind, &mut running);
    }
    let end = track.end.max(now);
    write_gap(out, &mut now, end, &mut running);
    out.extend_from_slice(&[0xFF, 0x2F, 0x00]);
}

/// Writes the time from `now` to `tick`.
fn write_gap(out: &mut Vec<u8>, now: &mut u64, tick: u64, running: &mut u8) {
    let mut gap = tick - *now;
    while gap > LARGEST {
        write_number(out, LARGEST as u32);
        out.extend_from_slice(&[0xFF, 0x01, 0x00]);
        *running = 0;
        gap -= LARGEST;
    }
    write_number(out, gap as u32);
    *now = tick;
}

fn write_number(out: &mut Vec<u8>, value: u32) {
    for shift in [21, 14, 7] {
        if value >> shift != 0 {
            out.push(0x80 | (value >> shift) as u8);
        }
    }
    out.push((value & 0x7F) as u8);
}

fn write_event(out: &mut Vec<u8>, kind: &EventKind, running: &mut u8) {
    // Only a channel message goes on from the last one's status.
    let before = std::mem::replace(running, 0);
    match kind {
        EventKind::Message(message) => {
            let bytes = message.encode();
            if bytes[0] >= 0xF0 {
                out.extend_from_slice(&[0xF7, 1, bytes[0]]);
                return;
            }
            let repeated = bytes[0] == before;
            out.extend_from_slice(&bytes[repeated as usize..]);
            *running = bytes[0];
        }
        EventKind::SysEx(data) => {
            let data = &data[..data.len().min(LARGEST as usize - 1)];
            out.push(0xF0);
            write_number(out, data.len() as u32 + 1);
            out.extend_from_slice(data);
            out.push(0xF7);
        }
        EventKind::Escape(data) => {
            out.push(0xF7);
            write_block(out, data);
        }
        EventKind::Meta(meta) => write_meta(out, meta),
    }
}

fn write_block(out: &mut Vec<u8>, data: &[u8]) {
    let data = &data[..data.len().min(LARGEST as usize)];
    write_number(out, data.len() as u32);
    out.extend_from_slice(data);
}

fn write_meta(out: &mut Vec<u8>, meta: &Meta) {
    let mut put = |kind: u8, data: &[u8]| {
        out.extend_from_slice(&[0xFF, kind]);
        write_block(out, data);
    };
    match meta {
        Meta::SequenceNumber(number) => put(0x00, &number.to_be_bytes()),
        Meta::Text(kind, text) => put(*kind as u8, text),
        Meta::ChannelPrefix(channel) => put(0x20, &[*channel]),
        Meta::Port(port) => put(0x21, &[*port]),
        Meta::Tempo(tempo) => put(0x51, &(*tempo).min(0xFF_FFFF).to_be_bytes()[1..]),
        Meta::SmpteOffset(data) => put(0x54, data),
        Meta::TimeSignature {
            numerator,
            denominator_power,
            clocks_per_click,
            thirty_seconds_per_quarter,
        } => put(
            0x58,
            &[
                *numerator,
                *denominator_power,
                *clocks_per_click,
                *thirty_seconds_per_quarter,
            ],
        ),
        Meta::KeySignature { sharps, minor } => put(0x59, &[*sharps as u8, *minor as u8]),
        Meta::Other(kind, data) => put(*kind, data),
    }
}
