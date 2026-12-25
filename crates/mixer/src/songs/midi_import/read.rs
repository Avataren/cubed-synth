//! A MIDI file as whole notes and values that move, before it knows of rows and patterns.
//!
//! A module hears one stream of messages, but an editor wants the file's tracks. So this
//! goes through the messages in the order `cubed_midi`'s `Sequence` and `Receiver` do and
//! keeps in mind which track of the file each came from. A pedal becomes the length of the
//! notes it holds.

use std::collections::{BTreeMap, HashMap};

use cubed_midi::channel::SysExEffect;
use cubed_midi::file::{decode_text, Division, DEFAULT_TEMPO, DEFAULT_TICKS_PER_QUARTER};
use cubed_midi::message::cc;
use cubed_midi::{
    Channel, Channels, EventKind, Format, Message, Meta, MidiFile, Parsed, StreamParser, TempoMap,
    TextKind, CHANNELS, DRUM_CHANNEL,
};

use crate::midi::MidiBank;

/// What a lane can follow of a channel, in the order of [`Line::moves`].
pub(super) const VOLUME: usize = 0;
pub(super) const PAN: usize = 1;
pub(super) const PITCH: usize = 2;
pub(super) const REVERB: usize = 3;
pub(super) const CHORUS: usize = 4;
pub(super) const MACROS: usize = 5;
pub(super) const TARGETS: usize = 9;

/// What the soft pedal leaves of a velocity, as the MIDI synth has it.
const SOFT_PEDAL: f32 = 0.67;
/// Further outputs of a file beyond the first that get channels of their own.
const MAX_PORTS: usize = 15;

/// A note from its key down to where it is let go, by the file's ticks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Held {
    pub on: u64,
    pub off: u64,
    pub key: u8,
    pub vel: u8,
}

/// The sound of the bank a note plays: an index of `programs()` or `kits()`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(super) enum BankSound {
    Program(usize),
    Kit(usize),
}

/// The notes of one track of the file on one channel with one sound.
#[derive(Clone, Debug)]
pub(super) struct Part {
    /// The track of the file.
    pub track: usize,
    /// Its channel: an index of [`Read::lines`].
    pub line: usize,
    pub sound: BankSound,
    /// What the file asked for: program and bank.
    pub program: u8,
    pub bank: (u8, u8),
    /// By start.
    pub notes: Vec<Held>,
    /// The notes that end where their key is struck again, though it was still down.
    pub struck_again: usize,
}

/// A channel of the file, or of one of its outputs.
#[derive(Clone, Debug, Default)]
pub(super) struct Line {
    /// 0 to 15.
    pub channel: u8,
    /// What each target moves to and when, the first at tick 0.
    pub moves: [Vec<(u64, f32)>; TARGETS],
    pub lost: Losses,
}

/// A whole file.
pub(super) struct Read {
    pub title: Option<String>,
    pub copyright: Option<String>,
    pub division: Division,
    pub tempo: TempoMap,
    /// Tempo changes in tick order, the first at tick 0.
    pub tempos: Vec<(u64, u32)>,
    /// `(tick, beats, the power of two a beat divides a whole note by)`, in tick order.
    pub signatures: Vec<(u64, u8, u8)>,
    pub markers: Vec<(u64, String)>,
    /// The name of each track of the file, if it has one.
    pub names: Vec<Option<String>>,
    /// The end of the longest track.
    pub end: u64,
    /// By the file's track, then channel, then where they begin.
    pub parts: Vec<Part>,
    pub lines: Vec<Line>,
    /// What is lost of the file as a whole.
    pub lost: Losses,
}

/// Things that are not kept, by name: how many, and the tick of the first.
#[derive(Clone, Debug, Default)]
pub(super) struct Losses(BTreeMap<Loss, (usize, u64)>);

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Loss {
    LeftOut,
    TooMany,
    TooLong,
    Doubled,
    NoDrum,
    PastTheKeys,
    Tempo,
    TempoChanges,
    Meter,
    Bend,
    Automation,
    Mono,
    Portamento,
    PolyPressure,
    Envelope,
    Vibrato,
    VibratoRange,
    Nrpn,
    Delay,
    SysEx,
    LoopPoints,
    Lyrics,
    Texts,
    Controller(u8),
}

impl Loss {
    pub fn text(self) -> String {
        match self {
            Loss::LeftOut => "notes of tracks past the 32nd",
            Loss::TooMany => "notes past what a song can hold",
            Loss::TooLong => "notes past the longest song",
            Loss::Doubled => "notes struck twice at once",
            Loss::NoDrum => "drums without a sound",
            Loss::PastTheKeys => "notes moved an octave to stay on the keys",
            Loss::Tempo => "tempos out of range",
            Loss::TempoChanges => "tempo changes",
            Loss::Meter => "time signatures",
            Loss::Bend => "bends of more than 24 semitones",
            Loss::Automation => "automation past what a song can hold",
            Loss::Mono => "notes of mono mode",
            Loss::Portamento => "portamento",
            Loss::PolyPressure => "poly pressure",
            Loss::Envelope => "attack, decay and release",
            Loss::Vibrato => "vibrato rate, depth and delay",
            Loss::VibratoRange => "vibrato range of the wheel",
            Loss::Nrpn => "sound edits (NRPN)",
            Loss::Delay => "delay send",
            Loss::SysEx => "system messages",
            Loss::LoopPoints => "loop points",
            Loss::Lyrics => "lyrics",
            Loss::Texts => "texts",
            Loss::Controller(n) => return format!("controller {n}"),
        }
        .to_owned()
    }
}

impl Losses {
    pub fn add(&mut self, what: Loss, tick: u64) {
        self.add_many(what, 1, tick);
    }

    pub fn add_many(&mut self, what: Loss, count: usize, tick: u64) {
        if count > 0 {
            let entry = self.0.entry(what).or_insert((0, tick));
            entry.0 += count;
            entry.1 = entry.1.min(tick);
        }
    }

    pub fn merge(&mut self, other: &Losses) {
        for (what, (count, tick)) in &other.0 {
            self.add_many(*what, *count, *tick);
        }
    }

    /// Each with how many and the tick of the first.
    pub fn iter(&self) -> impl Iterator<Item = (Loss, usize, u64)> + '_ {
        self.0
            .iter()
            .map(|(what, (count, tick))| (*what, *count, *tick))
    }
}

// ----- the messages in order --------------------------------------------------------------

#[derive(Clone, Copy)]
enum Kind {
    Message(Message),
    /// An index of `Stream::sysex`.
    SysEx(usize),
    /// A piece of a file of several begins.
    Piece,
}

#[derive(Clone, Copy)]
struct Item {
    tick: u64,
    track: u32,
    line: u32,
    kind: Kind,
}

/// Everything in the file's tracks, taken apart.
#[derive(Default)]
struct Stream {
    items: Vec<Item>,
    sysex: Vec<Vec<u8>>,
    tempos: Vec<(u64, u32)>,
    signatures: Vec<(u64, u8, u8)>,
    texts: Vec<(u64, usize, TextKind, String)>,
    /// The port of each item, until channels are shared out.
    ports: Vec<u8>,
    end: u64,
}

impl Stream {
    fn of(file: &MidiFile) -> Stream {
        let mut s = Stream::default();
        for (index, track) in file.tracks.iter().enumerate() {
            let start = if file.format == Format::Sequential {
                s.tempos.push((s.end, DEFAULT_TEMPO));
                s.signatures.push((s.end, 4, 2));
                s.push(s.end, index, 0, Kind::Piece);
                s.end
            } else {
                0
            };
            let mut port = 0;
            for event in &track.events {
                let tick = start.saturating_add(event.tick);
                s.event(tick, index, &mut port, &event.kind);
                s.end = s.end.max(tick);
            }
            s.end = s.end.max(start.saturating_add(track.end));
        }
        s
    }

    fn push(&mut self, tick: u64, track: usize, port: u8, kind: Kind) {
        let line = match kind {
            Kind::Message(m) => m.channel().unwrap_or(0) as u32,
            _ => 0,
        };
        self.items.push(Item {
            tick,
            track: track as u32,
            line,
            kind,
        });
        self.ports.push(port);
    }

    fn event(&mut self, tick: u64, track: usize, port: &mut u8, kind: &EventKind) {
        match kind {
            EventKind::Message(message) => self.message(tick, track, *port, *message),
            // Some files have several in one event.
            EventKind::SysEx(data) => {
                for part in data.split(|b| *b == 0xF7) {
                    let part = part.strip_prefix(&[0xF0]).unwrap_or(part);
                    self.exclusive(tick, track, *port, part);
                }
            }
            EventKind::Escape(data) => {
                let mut parser = StreamParser::new();
                for byte in data {
                    match parser.push(*byte) {
                        Some(Parsed::Message(m)) => self.message(tick, track, *port, m),
                        Some(Parsed::SysEx(data)) => self.exclusive(tick, track, *port, data),
                        None => {}
                    }
                }
            }
            EventKind::Meta(Meta::Port(number)) => *port = *number,
            EventKind::Meta(Meta::Tempo(tempo)) if *tempo > 0 => self.tempos.push((tick, *tempo)),
            EventKind::Meta(Meta::TimeSignature {
                numerator,
                denominator_power,
                ..
            }) if *numerator > 0 => {
                // (Past a 64th the bar map takes it for one.)
                self.signatures
                    .push((tick, *numerator, (*denominator_power).min(6)));
            }
            EventKind::Meta(Meta::Text(kind, text)) => {
                self.texts.push((tick, track, *kind, decode_text(text)));
            }
            EventKind::Meta(_) => {}
        }
    }

    fn message(&mut self, tick: u64, track: usize, port: u8, message: Message) {
        if let Some(channel) = message.channel() {
            let message = message.on_channel(channel & 0x0F).plain();
            self.push(tick, track, port, Kind::Message(message));
        }
    }

    fn exclusive(&mut self, tick: u64, track: usize, port: u8, data: &[u8]) {
        if !data.is_empty() {
            self.sysex.push(data.to_vec());
            self.push(tick, track, port, Kind::SysEx(self.sysex.len() - 1));
        }
    }

    /// Says which line each message is for: its channel's, or one of its own for a channel
    /// of a further output that has notes and a program and whose number an earlier output
    /// plays on already. Gives the channel of each line past the sixteenth, and the output
    /// it belongs to, counted from 1.
    fn share_out(&mut self) -> Vec<(u8, usize)> {
        let mut more = Vec::new();
        if self.ports.windows(2).all(|p| p[0] == p[1]) {
            return more;
        }
        // By port and channel: whether it has notes, and a program.
        let mut uses: BTreeMap<(u8, u8), (bool, bool)> = BTreeMap::new();
        for (item, port) in self.items.iter().zip(&self.ports) {
            if let Kind::Message(m) = item.kind {
                let u = uses.entry((*port, item.line as u8)).or_default();
                u.0 |= matches!(m, Message::NoteOn { .. });
                u.1 |= matches!(m, Message::ProgramChange { .. });
            }
        }
        let mut taken = 1u16 << DRUM_CHANNEL;
        let mut ports: Vec<u8> = Vec::new();
        let mut moved: BTreeMap<(u8, u8), u32> = BTreeMap::new();
        for ((port, channel), (notes, program)) in uses {
            if !notes {
                continue;
            }
            if program && channel != DRUM_CHANNEL && taken >> channel & 1 == 1 {
                if !ports.contains(&port) && ports.len() < MAX_PORTS {
                    ports.push(port);
                }
                if let Some(at) = ports.iter().position(|p| *p == port) {
                    moved.insert((port, channel), (CHANNELS + more.len()) as u32);
                    more.push((channel, at + 1));
                }
            } else {
                taken |= 1 << channel;
            }
        }
        for (item, port) in self.items.iter_mut().zip(&self.ports) {
            if let Some(line) = moved.get(&(*port, item.line as u8)) {
                item.line = *line;
            }
        }
        more
    }

    /// Puts each tick in the order a sequencer plays it: what ends and what sets before the
    /// notes that start, and the end of a note without a length after its start.
    fn order(&mut self) {
        self.ports = Vec::new();
        self.items.sort_by_key(|item| item.tick);
        let items = std::mem::take(&mut self.items);
        let mut out = Vec::with_capacity(items.len());
        let mut later: Vec<Item> = Vec::new();
        let mut open: HashMap<(u32, u32, u8), u32> = HashMap::new();
        let mut rest = &items[..];
        while let Some(first) = rest.first() {
            let (tick, after) = rest.split_at(rest.partition_point(|i| i.tick == first.tick));
            rest = after;
            for item in tick {
                let waits = match item.kind {
                    Kind::Message(m) => match m {
                        Message::NoteOn { .. } | Message::PolyPressure { .. } => true,
                        Message::NoteOff { key, .. } => {
                            match open.get_mut(&(item.track, item.line, key)) {
                                Some(n) if *n > 0 => {
                                    *n -= 1;
                                    false
                                }
                                // Of a note that starts in this tick, or of another track's.
                                _ => true,
                            }
                        }
                        Message::ControlChange { controller, .. } => {
                            matches!(controller, cc::SOSTENUTO | cc::PORTAMENTO_CONTROL)
                        }
                        _ => false,
                    },
                    _ => false,
                };
                if waits {
                    later.push(*item);
                } else {
                    out.push(*item);
                }
            }
            for item in &later {
                match item.kind {
                    Kind::Message(Message::NoteOn { key, .. }) => {
                        *open.entry((item.track, item.line, key)).or_default() += 1;
                    }
                    Kind::Message(Message::NoteOff { key, .. }) => {
                        if let Some(n) = open.get_mut(&(item.track, item.line, key)) {
                            *n = n.saturating_sub(1);
                        }
                    }
                    _ => {}
                }
            }
            out.append(&mut later);
        }
        self.items = out;
        self.drop_overlapped_ends();
    }

    /// Leaves out the ends of notes whose key the same track has struck again since, where
    /// another end follows: that one is the new note's.
    fn drop_overlapped_ends(&mut self) {
        let mut ends_next: HashMap<(u32, u32, u8), bool> = HashMap::new();
        let mut another_end = vec![false; self.items.len()];
        for (item, another) in self.items.iter().zip(&mut another_end).rev() {
            match item.kind {
                Kind::Message(Message::NoteOn { key, .. }) => {
                    ends_next.insert((item.track, item.line, key), false);
                }
                Kind::Message(Message::NoteOff { key, .. }) => {
                    let next = ends_next.insert((item.track, item.line, key), true);
                    *another = next.unwrap_or(false);
                }
                _ => {}
            }
        }
        let mut open: HashMap<(u32, u32, u8), u32> = HashMap::new();
        let mut another_end = another_end.into_iter();
        self.items.retain(|item| {
            let another_end = another_end.next().unwrap_or(false);
            match item.kind {
                Kind::Message(Message::NoteOn { key, .. }) => {
                    *open.entry((item.track, item.line, key)).or_default() += 1;
                    true
                }
                Kind::Message(Message::NoteOff { key, .. }) => {
                    let open = open.entry((item.track, item.line, key)).or_default();
                    let overlapped = *open >= 2;
                    *open = open.saturating_sub(1);
                    !(overlapped && another_end)
                }
                _ => true,
            }
        });
    }
}

// ----- the notes and the values -----------------------------------------------------------

/// A note whose end has not come.
#[derive(Clone, Copy)]
struct Open {
    track: u32,
    part: usize,
    note: usize,
    /// The key is down, not only held by a pedal.
    down: bool,
    /// The sostenuto pedal caught it.
    caught: bool,
}

/// What the reader knows of a line beside its channel's state.
#[derive(Default)]
struct Hand {
    /// By key.
    open: BTreeMap<u8, Vec<Open>>,
    last: Option<u8>,
    /// Data entry is for a maker's own parameter.
    nrpn: bool,
    glide_named: bool,
}

struct Reader<'a> {
    bank: &'a MidiBank,
    /// The module of the first output, and one for each further output with lines of its
    /// own.
    modules: Vec<Channels>,
    /// The module and the channel of each line.
    places: Vec<(usize, u8)>,
    hands: Vec<Hand>,
    lines: Vec<Line>,
    parts: Vec<Part>,
    known: HashMap<(u32, u32, BankSound), usize>,
    lost: Losses,
}

/// Reads a file. An error only when there is nothing in it to play at all.
pub(super) fn read(bytes: &[u8], bank: &MidiBank) -> Result<Read, String> {
    let file = MidiFile::parse(bytes).map_err(|e| e.to_string())?;
    let mut stream = Stream::of(&file);
    let more = stream.share_out();
    stream.order();
    let mut reader = Reader::new(bank, &more);
    for item in &stream.items {
        match item.kind {
            Kind::Message(m) => reader.message(item, m),
            Kind::SysEx(i) => reader.sysex(item.tick, &stream.sysex[i]),
            Kind::Piece => reader.piece(item.tick),
        }
    }
    let end = stream.end;
    reader.release_all(end);

    let names = names(&file, &stream.texts);
    let first = |kind: TextKind| {
        let text = stream.texts.iter().find(|t| t.2 == kind && t.1 == 0)?;
        Some(clean(&text.3)).filter(|t| !t.is_empty())
    };
    let title = first(TextKind::TrackName);
    let copyright = first(TextKind::Copyright);
    let mut lost = reader.lost;
    let mut markers = Vec::new();
    for (tick, _, kind, text) in &stream.texts {
        let text = clean(text);
        let mark = text.to_ascii_lowercase();
        let marker = matches!(kind, TextKind::Marker | TextKind::CuePoint);
        if (marker || *kind == TextKind::Text) && (mark == "loopstart" || mark == "loopend") {
            lost.add(Loss::LoopPoints, *tick);
        } else if marker && !text.is_empty() {
            markers.push((*tick, text));
        } else if *kind == TextKind::Lyric {
            lost.add(Loss::Lyrics, *tick);
        } else if *kind == TextKind::Text && *tick > 0 {
            // (Those at the start are remarks about the file.)
            lost.add(Loss::Texts, *tick);
        }
    }
    markers.sort_by_key(|m| m.0);

    let tempo = TempoMap::new(file.division, &stream.tempos);
    let mut tempos: Vec<(u64, u32)> = vec![(0, DEFAULT_TEMPO)];
    if matches!(file.division, Division::TicksPerQuarter(_)) {
        stream.tempos.sort_by_key(|t| t.0);
        for (tick, us) in stream.tempos {
            if tempos.last().is_some_and(|t| t.0 == tick) {
                tempos.pop();
            }
            if tempos.last().is_none_or(|t| t.1 != us) {
                tempos.push((tick, us));
            }
        }
    }
    let mut signatures = stream.signatures;
    signatures.sort_by_key(|s| s.0);

    let mut parts = reader.parts;
    parts.sort_by_key(|p| (p.track, p.line, p.notes.first().map_or(0, |n| n.on)));
    Ok(Read {
        title,
        copyright,
        division: file.division,
        tempo,
        tempos,
        signatures,
        markers,
        names,
        end,
        parts,
        lines: reader.lines,
        lost,
    })
}

/// What each track of the file calls itself: its name, else its instrument.
fn names(file: &MidiFile, texts: &[(u64, usize, TextKind, String)]) -> Vec<Option<String>> {
    let mut names: Vec<[Option<String>; 2]> = vec![[None, None]; file.tracks.len()];
    for (_, track, kind, text) in texts {
        let place = match kind {
            TextKind::TrackName => 0,
            TextKind::InstrumentName => 1,
            _ => continue,
        };
        let text = clean(text);
        if names[*track][place].is_none() && !text.is_empty() {
            names[*track][place] = Some(text);
        }
    }
    names.into_iter().map(|[a, b]| a.or(b)).collect()
}

/// A text of a file on one line of a sensible length.
fn clean(text: &str) -> String {
    const LONGEST: usize = 80;
    let words: Vec<&str> = text
        .split(|c: char| c.is_whitespace() || c.is_control())
        .filter(|w| !w.is_empty())
        .collect();
    words.join(" ").chars().take(LONGEST).collect()
}

impl<'a> Reader<'a> {
    fn new(bank: &'a MidiBank, more: &[(u8, usize)]) -> Reader<'a> {
        let further = more.iter().map(|m| m.1).max().unwrap_or(0);
        let places: Vec<(usize, u8)> = (0..CHANNELS as u8)
            .map(|c| (0, c))
            .chain(more.iter().map(|(channel, module)| (*module, *channel)))
            .collect();
        let mut reader = Reader {
            bank,
            modules: vec![Channels::default(); further + 1],
            hands: places.iter().map(|_| Hand::default()).collect(),
            lines: places
                .iter()
                .map(|p| Line {
                    channel: p.1,
                    ..Line::default()
                })
                .collect(),
            places,
            parts: Vec::new(),
            known: HashMap::new(),
            lost: Losses::default(),
        };
        reader.follow_all(0);
        reader
    }

    fn channel(&self, line: usize) -> &Channel {
        let (module, channel) = self.places[line];
        &self.modules[module][channel]
    }

    /// Writes down where a line's values are now, if they moved.
    fn follow(&mut self, line: usize, tick: u64) {
        let (module, channel) = self.places[line];
        let m = &self.modules[module];
        let c = &m[channel];
        let centred = |v: i8| {
            if v >= 0 {
                0.5 + v as f32 / 126.0
            } else {
                0.5 + v as f32 / 128.0
            }
        };
        let now = [
            m.gain(channel),
            (c.pan.max(1) as f32 - 64.0) / 63.0,
            // Whole semitones go into the notes.
            m.pitch(channel) - whole_semitones(m, channel) as f32,
            c.reverb as f32 / 127.0,
            c.chorus as f32 / 127.0,
            c.modulation.max(c.pressure) as f32 / 127.0,
            centred(c.cutoff),
            centred(c.resonance),
            c.breath as f32 / 127.0,
        ];
        for (moves, value) in self.lines[line].moves.iter_mut().zip(now) {
            match moves.last_mut() {
                Some(last) if last.1 == value => {}
                Some(last) if last.0 == tick => last.1 = value,
                _ => moves.push((tick, value)),
            }
        }
    }

    fn follow_all(&mut self, tick: u64) {
        for line in 0..self.lines.len() {
            self.follow(line, tick);
        }
    }

    fn message(&mut self, item: &Item, message: Message) {
        let (line, tick) = (item.line as usize, item.tick);
        match message {
            Message::NoteOn { key, velocity, .. } => self.strike(item, key, velocity),
            Message::NoteOff { key, .. } => self.lift(item, key),
            Message::PolyPressure { .. } => self.lines[line].lost.add(Loss::PolyPressure, tick),
            Message::ControlChange {
                controller, value, ..
            } => self.control(line, tick, controller, value & 0x7F, message),
            _ => {
                self.tell(line, message);
                self.follow(line, tick);
            }
        }
    }

    fn tell(&mut self, line: usize, message: Message) {
        let (module, channel) = self.places[line];
        self.modules[module].message(message.on_channel(channel));
    }

    fn control(&mut self, line: usize, tick: u64, controller: u8, value: u8, message: Message) {
        let before = *self.channel(line);
        self.tell(line, message);
        let now = *self.channel(line);
        self.follow(line, tick);
        if now.sostenuto && !before.sostenuto {
            for open in self.hands[line].open.values_mut().flatten() {
                open.caught = open.down;
            }
        } else if before.sostenuto && !now.sostenuto {
            for open in self.hands[line].open.values_mut().flatten() {
                open.caught = false;
            }
        }
        if (before.sustained(), before.sostenuto) != (now.sustained(), now.sostenuto) {
            self.end_unheld(line, tick);
        }
        let hand = &mut self.hands[line];
        let lost = &mut self.lines[line].lost;
        match controller {
            cc::ALL_SOUND_OFF => self.end_where(line, tick, |_| true),
            cc::ALL_NOTES_OFF | cc::OMNI_OFF | cc::OMNI_ON | cc::MONO | cc::POLY => {
                for open in hand.open.values_mut().flatten() {
                    open.down = false;
                }
                self.end_unheld(line, tick);
            }
            cc::NRPN_LSB | cc::NRPN_MSB => hand.nrpn = true,
            cc::RPN_LSB | cc::RPN_MSB => hand.nrpn = false,
            cc::DATA_MSB if hand.nrpn => lost.add(Loss::Nrpn, tick),
            cc::PORTAMENTO_CONTROL => hand.glide_named = true,
            cc::ATTACK | cc::DECAY | cc::RELEASE if value != 64 => lost.add(Loss::Envelope, tick),
            cc::VIBRATO_RATE | cc::VIBRATO_DEPTH | cc::VIBRATO_DELAY if value != 64 => {
                lost.add(Loss::Vibrato, tick);
            }
            cc::DELAY if value > 0 => lost.add(Loss::Delay, tick),
            cc::RPG_MAKER_LOOP => self.lost.add(Loss::LoopPoints, tick),
            cc::BANK_MSB
            | cc::MODULATION
            | cc::BREATH
            | cc::PORTAMENTO_TIME
            | cc::DATA_MSB
            | cc::VOLUME
            | cc::PAN
            | cc::EXPRESSION
            | cc::BANK_LSB
            | cc::DATA_LSB
            | cc::SUSTAIN..=cc::SOFT
            | cc::RESONANCE..=cc::VIBRATO_DELAY
            | cc::REVERB
            | cc::CHORUS
            | cc::DELAY
            | cc::DATA_INCREMENT
            | cc::DATA_DECREMENT
            | cc::RESET_CONTROLLERS => {}
            other if value > 0 && other < 120 => lost.add(Loss::Controller(other), tick),
            _ => {}
        }
        if now.modulation_range != before.modulation_range {
            self.lines[line].lost.add(Loss::VibratoRange, tick);
        }
    }

    fn sysex(&mut self, tick: u64, data: &[u8]) {
        let mut effect = SysExEffect::None;
        for module in &mut self.modules {
            effect = module.sysex(data);
        }
        match effect {
            SysExEffect::None => self.lost.add(Loss::SysEx, tick),
            SysExEffect::Changed => self.follow_all(tick),
            SysExEffect::Reset => {
                self.release_all(tick);
                self.follow_all(tick);
            }
        }
    }

    /// The next piece of a file of several: it begins on a module that was just turned on.
    fn piece(&mut self, tick: u64) {
        self.release_all(tick);
        self.modules.fill(Channels::default());
        for hand in &mut self.hands {
            *hand = Hand::default();
        }
        self.follow_all(tick);
    }

    fn strike(&mut self, item: &Item, key: u8, velocity: u8) {
        let (line, tick) = (item.line as usize, item.tick);
        let (module, channel) = self.places[line];
        let c = *self.channel(line);
        let hand = &mut self.hands[line];
        let last = hand.last.replace(key);
        let glides = std::mem::take(&mut hand.glide_named) || c.portamento;
        if glides && !c.drums && last.is_some_and(|last| last != key) {
            self.lines[line].lost.add(Loss::Portamento, tick);
        }
        if c.mono && !c.drums {
            let held = self.hands[line].open.values().flatten();
            if held.filter(|o| o.down).count() > 0 {
                self.lines[line].lost.add(Loss::Mono, tick);
            }
            self.end_where(line, tick, |_| true);
        } else {
            // A key has one note at a time, but two tracks can both have a finger on it.
            for o in self.hands[line].open.get(&key).into_iter().flatten() {
                if o.track == item.track && o.down {
                    self.parts[o.part].struck_again += 1;
                }
            }
            self.end_key(line, tick, key, |o| o.track == item.track || !o.down);
        }

        let mut vel = velocity.clamp(1, 127);
        if c.soft {
            vel = ((vel as f32 * SOFT_PEDAL) as u8).max(1);
        }
        let mut pitch = key as i32;
        if !c.drums {
            pitch += whole_semitones(&self.modules[module], channel);
            if !(0..128).contains(&pitch) {
                self.lines[line].lost.add(Loss::PastTheKeys, tick);
                pitch = if pitch < 0 {
                    pitch.rem_euclid(12)
                } else {
                    116 + (pitch - 116) % 12
                };
            }
        }
        let Some(part) = self.part(item, &c) else {
            return;
        };
        let notes = &mut self.parts[part].notes;
        notes.push(Held {
            on: tick,
            off: tick,
            key: pitch as u8,
            vel,
        });
        let open = Open {
            track: item.track,
            part,
            note: notes.len() - 1,
            down: true,
            caught: false,
        };
        self.hands[line].open.entry(key).or_default().push(open);
    }

    /// The part a note belongs to.
    fn part(&mut self, item: &Item, c: &Channel) -> Option<usize> {
        let sound = if c.drums {
            let kit = self.bank.kit(c.program)?;
            let kits = self.bank.kits();
            BankSound::Kit(kits.iter().position(|k| std::ptr::eq(k, kit))?)
        } else {
            let program = self.bank.program(c.bank_msb, c.bank_lsb, c.program)?;
            let programs = self.bank.programs();
            BankSound::Program(programs.iter().position(|p| std::ptr::eq(p, program))?)
        };
        let known = (item.track, item.line, sound);
        if let Some(part) = self.known.get(&known) {
            return Some(*part);
        }
        self.parts.push(Part {
            track: item.track as usize,
            line: item.line as usize,
            sound,
            program: c.program,
            bank: (c.bank_msb, c.bank_lsb),
            notes: Vec::new(),
            struck_again: 0,
        });
        self.known.insert(known, self.parts.len() - 1);
        Some(self.parts.len() - 1)
    }

    fn lift(&mut self, item: &Item, key: u8) {
        let (line, tick) = (item.line as usize, item.tick);
        let sustained = self.channel(line).sustained();
        let Some(open) = self.hands[line].open.get_mut(&key) else {
            return;
        };
        // Its own track's, else the one struck first: some files end notes from elsewhere.
        let mine = open.iter().position(|o| o.track == item.track && o.down);
        let Some(i) = mine.or_else(|| open.iter().position(|o| o.down)) else {
            return;
        };
        open[i].down = false;
        if !sustained && !open[i].caught {
            let o = open.remove(i);
            self.parts[o.part].notes[o.note].off = tick;
        }
    }

    /// Ends the notes nobody and nothing holds.
    fn end_unheld(&mut self, line: usize, tick: u64) {
        if !self.channel(line).sustained() {
            self.end_where(line, tick, |o| !o.down && !o.caught);
        }
    }

    fn end_where(&mut self, line: usize, tick: u64, ends: impl Fn(&Open) -> bool) {
        let mut open = std::mem::take(&mut self.hands[line].open);
        open.retain(|_, notes| {
            retain_open(&mut self.parts, notes, tick, &ends);
            !notes.is_empty()
        });
        self.hands[line].open = open;
    }

    fn end_key(&mut self, line: usize, tick: u64, key: u8, ends: impl Fn(&Open) -> bool) {
        if let Some(notes) = self.hands[line].open.get_mut(&key) {
            retain_open(&mut self.parts, notes, tick, &ends);
        }
    }

    fn release_all(&mut self, tick: u64) {
        for line in 0..self.hands.len() {
            self.end_where(line, tick, |_| true);
        }
    }
}

fn retain_open(
    parts: &mut [Part],
    notes: &mut Vec<Open>,
    tick: u64,
    ends: &impl Fn(&Open) -> bool,
) {
    notes.retain(|o| {
        let over = ends(o);
        if over {
            parts[o.part].notes[o.note].off = tick;
        }
        !over
    });
}

/// How far a module's transposition and a channel's coarse tuning move its notes.
fn whole_semitones(module: &Channels, channel: u8) -> i32 {
    let c = &module[channel];
    if c.drums {
        0
    } else {
        c.coarse_tune as i32 + module.master.transpose as i32
    }
}

/// How the file's ticks become a song's: 240 to a row.
#[derive(Clone, Copy, Debug)]
pub(super) struct Scale {
    pub rows_per_quarter: u8,
    /// Song ticks of a file's tick, as a fraction.
    num: u128,
    den: u128,
}

pub(super) const TICKS_PER_ROW: u64 = 240;

impl Scale {
    pub fn new(division: Division, rows_per_quarter: u8) -> Scale {
        let quarter = TICKS_PER_ROW as u128 * rows_per_quarter as u128;
        let (num, den) = match division {
            // No quarters there: half a second is one, at 120.
            Division::Smpte {
                frames_per_second,
                ticks_per_frame,
            } if frames_per_second > 0 && ticks_per_frame > 0 => match frames_per_second {
                29 => (quarter * 2 * 1001, 30_000 * ticks_per_frame as u128),
                fps => (quarter * 2, fps as u128 * ticks_per_frame as u128),
            },
            Division::TicksPerQuarter(ticks) if ticks > 0 => (quarter, ticks as u128),
            _ => (quarter, DEFAULT_TICKS_PER_QUARTER as u128),
        };
        Scale {
            rows_per_quarter,
            num,
            den,
        }
    }

    /// The song tick nearest a file's.
    pub fn tick(&self, midi: u64) -> u64 {
        let tick = (midi as u128 * self.num + self.den / 2) / self.den;
        u64::try_from(tick).unwrap_or(u64::MAX)
    }

    /// Where a file's tick is, in rows.
    pub fn rows(&self, midi: u64) -> f64 {
        midi as f64 * self.num as f64 / self.den as f64 / TICKS_PER_ROW as f64
    }

    /// When a row starts, in seconds.
    pub fn seconds(&self, tempo: &TempoMap, row: u64) -> f64 {
        let at = row as u128 * TICKS_PER_ROW as u128 * self.den;
        let whole = u64::try_from(at / self.num).unwrap_or(u64::MAX - 1);
        let part = (at % self.num) as f64 / self.num as f64;
        let start = tempo.seconds_at(whole);
        if part == 0.0 {
            start
        } else {
            start + part * (tempo.seconds_at(whole.saturating_add(1)) - start)
        }
    }
}
