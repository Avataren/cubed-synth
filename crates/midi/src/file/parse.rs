//! The reader. Files in the wild have wrong lengths, wrong counts, missing
//! ends and other programs' bytes around them, and people expect those to
//! play. So nothing here is an error as long as a track can be found; what
//! makes no sense is stepped over.
//!
//! What keeps a hostile file harmless: the reader only moves forward (looking
//! for the next track never covers the same bytes twice), and it allocates for
//! events it has read, never for a size the file claims. The smallest event is
//! two bytes in the file and 40 in memory, which bounds a parsed file at a
//! small multiple of its size.

use super::{
    Division, EventKind, Format, Meta, MidiFile, ParseError, TextKind, Track, TrackEvent,
    DEFAULT_TICKS_PER_QUARTER,
};
use crate::message::{data_bytes, Message};

const HEADER: &[u8; 4] = b"MThd";
const TRACK: &[u8; 4] = b"MTrk";

impl MidiFile {
    /// Reads a MIDI file, plain or in a RIFF wrapper (`.rmi`).
    ///
    /// It takes what players in practice take: bytes before the header, a
    /// missing or odd header, chunks it does not know, fewer tracks than the
    /// header counts, a chunk length that is wrong, tracks cut short or without
    /// an end, a running status that goes on after a meta event. It fails only
    /// when there is no track in the file at all.
    ///
    /// Tracks past the header's count are not played: sequencers that saved
    /// over a longer file left its old tracks behind the new ones (much of
    /// Ultima Online's music is like that). A count of 0 is no count.
    pub fn parse(bytes: &[u8]) -> Result<MidiFile, ParseError> {
        if bytes.is_empty() {
            return Err(ParseError::Empty);
        }
        let bytes = unwrap_riff(bytes);
        let (mut format, division, count, first) = match find(bytes, 0, HEADER) {
            Some(at) => read_header(bytes, at),
            // Tracks with no header still have their notes.
            None => match find(bytes, 0, TRACK) {
                Some(at) => (
                    Format::Parallel,
                    Division::TicksPerQuarter(DEFAULT_TICKS_PER_QUARTER),
                    usize::MAX,
                    at,
                ),
                None => return Err(what_it_is(bytes)),
            },
        };
        let tracks = read_tracks(bytes, first, count);
        if tracks.is_empty() {
            return Err(ParseError::NoTracks);
        }
        if format == Format::Single && tracks.len() > 1 {
            format = Format::Parallel;
        }
        Ok(MidiFile {
            format,
            division,
            tracks,
        })
    }
}

/// Where `id` next stands, from `from` on.
fn find(bytes: &[u8], from: usize, id: &[u8; 4]) -> Option<usize> {
    let rest = bytes.get(from..)?;
    rest.windows(4).position(|w| w == id).map(|at| from + at)
}

fn u16_at(bytes: &[u8], at: usize) -> Option<u16> {
    let b = bytes.get(at..at + 2)?;
    Some(u16::from_be_bytes([b[0], b[1]]))
}

fn length_at(bytes: &[u8], at: usize) -> Option<usize> {
    let b = bytes.get(at..at + 4)?;
    usize::try_from(u32::from_be_bytes([b[0], b[1], b[2], b[3]])).ok()
}

/// The MIDI file inside a RIFF `RMID` file: its `data` chunk, so that what
/// follows it (a sound bank, titles) is not taken for tracks. Any other bytes
/// come back as they are.
fn unwrap_riff(bytes: &[u8]) -> &[u8] {
    if !bytes.starts_with(b"RIFF") || bytes.get(8..12) != Some(b"RMID") {
        return bytes;
    }
    let mut at = 12;
    while let Some(head) = bytes.get(at..at + 8) {
        let size = u32::from_le_bytes([head[4], head[5], head[6], head[7]]) as usize;
        let body = at + 8;
        let end = body.saturating_add(size).min(bytes.len());
        if &head[..4] == b"data" {
            // A size nobody filled in: the rest of the file.
            let end = if size < 14 { bytes.len() } else { end };
            return &bytes[body..end];
        }
        // RIFF chunks are padded to an even length.
        at = end.saturating_add(size & 1);
    }
    bytes
}

/// A better answer than "not MIDI" for the formats that go by the same names.
fn what_it_is(bytes: &[u8]) -> ParseError {
    const OTHERS: [(&[u8], &str); 5] = [
        (b"MUS\x1a", "a Doom MUS file"),
        (b"FORM", "an IFF file (XMI music, perhaps)"),
        (b"HMI-MIDISONG", "an HMI song"),
        (b"HMIMIDIP", "an HMP song"),
        (b"RIFF", "a RIFF file with no MIDI in it"),
    ];
    OTHERS
        .iter()
        .find(|(magic, _)| bytes.starts_with(magic))
        .map_or(ParseError::NotMidi, |(_, name)| {
            ParseError::OtherFormat(name)
        })
}

/// The header chunk at `at`: the format, the division, the most tracks there
/// are, and where to go on. A field the file is too short for has its usual
/// value.
fn read_header(bytes: &[u8], at: usize) -> (Format, Division, usize, usize) {
    let format = match u16_at(bytes, at + 8) {
        Some(0) => Format::Single,
        Some(2) => Format::Sequential,
        _ => Format::Parallel,
    };
    let count = match u16_at(bytes, at + 10) {
        None | Some(0) => usize::MAX,
        Some(count) => count as usize,
    };
    let raw = u16_at(bytes, at + 12).unwrap_or(DEFAULT_TICKS_PER_QUARTER);
    let division = if raw & 0x8000 == 0 {
        Division::TicksPerQuarter(raw)
    } else {
        Division::Smpte {
            frames_per_second: (256 - (raw >> 8)) as u8,
            ticks_per_frame: raw as u8,
        }
    };
    let length = length_at(bytes, at + 4).unwrap_or(0);
    let next = Some(at + 8)
        .and_then(|body| body.checked_add(length))
        .filter(|&end| length >= 6 && is_chunk(bytes, end))
        .or_else(|| find(bytes, at + 8, TRACK))
        .unwrap_or(bytes.len());
    (format, division, count, next)
}

/// Whether a chunk could start at `at`: a track or a header, or a printable
/// name with a length the file has room for.
fn is_chunk(bytes: &[u8], at: usize) -> bool {
    let Some(id) = bytes.get(at..at.saturating_add(4)) else {
        return false;
    };
    id == TRACK
        || id == HEADER
        || (id.iter().all(|b| (0x20..0x7F).contains(b))
            && length_at(bytes, at + 4).is_some_and(|length| length <= bytes.len() - at - 8))
}

/// The tracks from `first` on, `count` of them at most.
fn read_tracks(bytes: &[u8], first: usize, count: usize) -> Vec<Track> {
    let mut tracks = Vec::new();
    let mut at = first;
    while let (Some(id), Some(length)) = (bytes.get(at..at + 4), length_at(bytes, at + 4)) {
        if tracks.len() == count {
            break;
        }
        let body = at + 8;
        // The length counts when the file or another chunk begins where it
        // ends. When it is wrong, the chunk goes on to the next track.
        let end = body
            .checked_add(length)
            .filter(|&end| end == bytes.len() || is_chunk(bytes, end));
        if id == TRACK {
            let end = end
                .or_else(|| find(bytes, body, TRACK))
                .unwrap_or(bytes.len());
            tracks.push(read_track(&bytes[body..end]));
            at = end;
        } else if id == HEADER && !tracks.is_empty() {
            // Another file glued on behind this one.
            break;
        } else {
            match end.or_else(|| find(bytes, at + 1, TRACK)) {
                Some(next) => at = next,
                None => break,
            }
        }
    }
    tracks
}

/// A track's bytes, read from the front; every read gives what is left when
/// there is less than was asked for.
struct Reader<'a> {
    bytes: &'a [u8],
}

impl<'a> Reader<'a> {
    fn byte(&mut self) -> Option<u8> {
        let (first, rest) = self.bytes.split_first()?;
        self.bytes = rest;
        Some(*first)
    }

    /// A variable-length number: seven bits a byte, at most four bytes.
    fn number(&mut self) -> Option<u32> {
        let mut value = 0;
        for _ in 0..4 {
            let byte = self.byte()?;
            value = (value << 7) | (byte & 0x7F) as u32;
            if byte < 0x80 {
                break;
            }
        }
        Some(value)
    }

    /// The bytes of an event that starts with its length.
    fn block(&mut self) -> &'a [u8] {
        let length = self.number().unwrap_or(0) as usize;
        let (block, rest) = self.bytes.split_at(length.min(self.bytes.len()));
        self.bytes = rest;
        block
    }

    /// A system exclusive's data. One that claims more than the track has ends
    /// at its `F7`, if there is one, and the events after that are kept.
    fn sysex_block(&mut self) -> &'a [u8] {
        let before = self.bytes;
        let length = self.number().unwrap_or(0) as usize;
        if length > self.bytes.len() {
            if let Some(end) = self.bytes.iter().position(|b| *b == 0xF7) {
                let (block, rest) = self.bytes.split_at(end + 1);
                self.bytes = rest;
                return block;
            }
        }
        self.bytes = before;
        self.block()
    }
}

/// A system exclusive whose first packet did not end it.
struct Unfinished {
    tick: u64,
    /// Where in the track's events it belongs if no packet ever ends it.
    at: usize,
    data: Vec<u8>,
}

fn read_track(bytes: &[u8]) -> Track {
    let mut reader = Reader { bytes };
    let mut track = Track::default();
    let mut tick = 0u64;
    // The status of the last channel message. By the standard a meta event or
    // a system exclusive ends it; files that go on regardless are common, and
    // in a correct file it makes no difference.
    let mut running = 0u8;
    let mut unfinished: Option<Unfinished> = None;
    let mut end = None;

    while let Some(delta) = reader.number() {
        let Some(mut byte) = reader.byte() else { break };
        tick += delta as u64;
        // Data bytes with no status to belong to.
        while byte < 0x80 && running == 0 {
            match reader.byte() {
                Some(next) => byte = next,
                None => break,
            }
        }
        match byte {
            0xF0 => {
                finish(&mut track, unfinished.take());
                let data = reader.sysex_block();
                match data.split_last() {
                    Some((0xF7, data)) => push(&mut track, tick, EventKind::SysEx(data.to_vec())),
                    _ => {
                        unfinished = Some(Unfinished {
                            tick,
                            at: track.events.len(),
                            data: data.to_vec(),
                        })
                    }
                }
            }
            0xF7 => {
                let data = reader.sysex_block();
                match (&mut unfinished, data.split_last()) {
                    (None, _) => push(&mut track, tick, EventKind::Escape(data.to_vec())),
                    (Some(so_far), Some((0xF7, last))) => {
                        so_far.data.extend_from_slice(last);
                        let whole = std::mem::take(&mut so_far.data);
                        unfinished = None;
                        push(&mut track, tick, EventKind::SysEx(whole));
                    }
                    (Some(so_far), _) => so_far.data.extend_from_slice(data),
                }
            }
            0xFF => {
                let Some(kind) = reader.byte() else { break };
                let data = reader.block();
                if kind == 0x2F {
                    end = Some(tick);
                    break;
                }
                push(&mut track, tick, EventKind::Meta(read_meta(kind, data)));
            }
            // System messages have no business in a file: over with their data.
            0xF1..=0xFE => {
                for _ in 0..data_bytes(byte) {
                    reader.byte();
                }
            }
            _ => {
                finish(&mut track, unfinished.take());
                let (status, first) = if byte < 0x80 {
                    (running, Some(byte))
                } else {
                    (byte, reader.byte())
                };
                // Still 0 when the track ran out looking for a status.
                if status == 0 {
                    break;
                }
                running = status;
                let second = if data_bytes(status) == 2 {
                    reader.byte()
                } else {
                    Some(0)
                };
                let (Some(first), Some(second)) = (first, second) else {
                    break;
                };
                if let Some(message) = Message::from_parts(status, first, second) {
                    push(&mut track, tick, EventKind::Message(message));
                }
            }
        }
    }
    finish(&mut track, unfinished);
    let last = track.events.last().map_or(0, |event| event.tick);
    track.end = end.unwrap_or(last);
    track.events.shrink_to_fit();
    track
}

fn push(track: &mut Track, tick: u64, kind: EventKind) {
    track.events.push(TrackEvent { tick, kind });
}

/// Files leave out the `F7` of a complete system exclusive, so one that no
/// packet ended counts as whole, at the time it began.
fn finish(track: &mut Track, unfinished: Option<Unfinished>) {
    if let Some(Unfinished { tick, at, data }) = unfinished {
        let kind = EventKind::SysEx(data);
        track.events.insert(at, TrackEvent { tick, kind });
    }
}

fn read_meta(kind: u8, data: &[u8]) -> Meta {
    if let Some(text) = TextKind::from_byte(kind) {
        return Meta::Text(text, data.to_vec());
    }
    match (kind, data) {
        (0x00, [high, low, ..]) => Meta::SequenceNumber(u16::from_be_bytes([*high, *low])),
        (0x20, [channel, ..]) => Meta::ChannelPrefix(*channel),
        (0x21, [port, ..]) => Meta::Port(*port),
        (0x51, [a, b, c, ..]) => Meta::Tempo(u32::from_be_bytes([0, *a, *b, *c])),
        (0x54, [a, b, c, d, e, ..]) => Meta::SmpteOffset([*a, *b, *c, *d, *e]),
        (0x58, [numerator, denominator_power, rest @ ..]) => Meta::TimeSignature {
            numerator: *numerator,
            denominator_power: *denominator_power,
            clocks_per_click: rest.first().copied().unwrap_or(24),
            thirty_seconds_per_quarter: rest.get(1).copied().unwrap_or(8),
        },
        (0x59, [sharps, minor, ..]) => Meta::KeySignature {
            sharps: *sharps as i8,
            minor: *minor != 0,
        },
        _ => Meta::Other(kind, data.to_vec()),
    }
}
