//! What is joined in a song: found before it is played.

use cubed_midi::{KeyEvent, Receiver, Sequence, CHANNELS};

use super::{Join, Sung, Tie};

/// What an event of the song means to a line.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Step {
    /// A note begins: how it goes on from the one before it, and when the next goes on from it,
    /// in seconds of the song.
    Starts {
        joins: Option<Tie>,
        next: Option<(f32, Tie)>,
    },
    /// The note of a key ends, and yet its breath goes on to the next, so many seconds later.
    Ends { key: u8, until: f32 },
}

/// The lines of a song: what is joined, by the events' numbers
/// ([`Sequencer::advance_numbered`](cubed_midi::Sequencer::advance_numbered)).
///
/// Two notes of a channel that follow each other are joined if they are of one program, no more
/// than an octave apart, and alone: no third note sounds as the second begins, neither begins
/// together with another, no pedal holds the first. The first ends about where the second begins:
/// a little later, as fingers do, or a little earlier. Then it is a slur. The same key again,
/// a wider gap or a strong accent is tongued. Everything else begins as it always did, and what
/// is played detached stays detached.
#[derive(Clone, Debug, Default)]
pub(crate) struct Lines {
    /// By number, in order.
    steps: Vec<(u32, Step)>,
}

/// A note of the song.
#[derive(Clone, Copy, Debug)]
struct Note {
    on: u32,
    /// The event it ended with, unless it slid on.
    off: Option<u32>,
    key: u8,
    velocity: u8,
    start: f64,
    end: f64,
    /// Program and bank.
    sound: (u8, u8, u8),
    /// It is meant to ring with others: a pedal is down as it begins, or held it.
    rings: bool,
    /// The song itself ties it to the note before: mono mode, or portamento control.
    slid: bool,
}

impl Note {
    fn sung(&self) -> Sung {
        Sung {
            key: self.key,
            velocity: self.velocity,
            start: self.start,
            end: self.end,
        }
    }
}

impl Lines {
    /// Goes through a song. Allocates: off the audio thread.
    pub(crate) fn of(sequence: &Sequence) -> Lines {
        let mut steps = Vec::new();
        for notes in &notes_of(sequence) {
            // Until when anything sounds that is older than the two.
            let mut before = f64::MIN;
            let mut joins = None;
            for (i, note) in notes.iter().enumerate() {
                let next = notes.get(i + 1);
                let tie = next.and_then(|next| tie(note, next, notes.get(i + 2), before));
                let next = next.zip(tie);
                let seconds = next.map(|(next, tie)| ((next.start - note.start) as f32, tie));
                if joins.is_some() || next.is_some() {
                    let next = seconds;
                    steps.push((note.on, Step::Starts { joins, next }));
                }
                if let (Some((next, tie)), Some(off)) = (next, note.off) {
                    if tie.join == Join::Slurred && next.start >= note.end {
                        let until = (next.start - note.end) as f32;
                        steps.push((
                            off,
                            Step::Ends {
                                key: note.key,
                                until,
                            },
                        ));
                    }
                }
                joins = tie;
                before = before.max(note.end);
            }
        }
        steps.sort_by_key(|(event, _)| *event);
        Lines { steps }
    }

    /// What event number `event` means to the lines.
    pub(crate) fn at(&self, event: u32) -> impl Iterator<Item = Step> + '_ {
        let from = self.steps.partition_point(|(at, _)| *at < event);
        let ours = self.steps[from..].iter();
        ours.take_while(move |(at, _)| *at == event)
            .map(|(_, s)| *s)
    }
}

/// The notes of each channel in the order they begin, as a synth hears them: with the pedals, and
/// the modes of the channel.
fn notes_of(sequence: &Sequence) -> [Vec<Note>; CHANNELS] {
    let mut notes: [Vec<Note>; CHANNELS] = std::array::from_fn(|_| Vec::new());
    // Where the note of each key is.
    let mut sounding = [[None::<usize>; 128]; CHANNELS];
    let mut receiver = Receiver::new();
    let mut heard = Vec::new();
    for (number, (tick, event)) in sequence.events().enumerate() {
        heard.clear();
        receiver.event(event, |event| heard.push(event));
        if heard.is_empty() {
            continue;
        }
        let number = number as u32;
        let now = sequence.tempo().seconds_at(tick);
        for event in &heard {
            let (KeyEvent::On { channel, .. }
            | KeyEvent::Slide { channel, .. }
            | KeyEvent::Held { channel, .. }
            | KeyEvent::Off { channel, .. }
            | KeyEvent::Cut { channel, .. }
            | KeyEvent::Silence { channel }) = *event;
            let state = &receiver.channels[channel];
            if state.drums {
                continue;
            }
            let (notes, sounding) = (
                &mut notes[channel as usize],
                &mut sounding[channel as usize],
            );
            let mut begin = |key: u8, velocity: u8, slid: bool| {
                sounding[key as usize] = Some(notes.len());
                notes.push(Note {
                    on: number,
                    off: None,
                    key,
                    velocity,
                    start: now,
                    end: f64::INFINITY,
                    sound: (state.program, state.bank_msb, state.bank_lsb),
                    rings: state.sustained() || state.sostenuto,
                    slid,
                });
            };
            match *event {
                KeyEvent::On { key, velocity, .. } => begin(key, velocity, false),
                KeyEvent::Slide {
                    from, to, velocity, ..
                } => {
                    begin(to, velocity, true);
                    if let Some(i) = sounding[from as usize].take() {
                        notes[i].end = now;
                    }
                }
                KeyEvent::Held { key, .. } => {
                    if let Some(i) = sounding[key as usize] {
                        notes[i].rings = true;
                    }
                }
                KeyEvent::Off { key, .. } | KeyEvent::Cut { key, .. } => {
                    if let Some(i) = sounding[key as usize].take() {
                        (notes[i].end, notes[i].off) = (now, Some(number));
                    }
                }
                KeyEvent::Silence { .. } => {
                    for i in sounding.iter_mut().filter_map(Option::take) {
                        (notes[i].end, notes[i].rings) = (now, true);
                    }
                }
            }
        }
    }
    notes
}

/// How `y` goes on from `x`, the note before it. `z` is the one after, and what is older than both
/// sounds until `before`.
fn tie(x: &Note, y: &Note, z: Option<&Note>, before: f64) -> Option<Tie> {
    if x.sound != y.sound {
        return None;
    }
    let (first, second) = (x.sung(), y.sung());
    if y.slid {
        return Some(Join::Slurred.of(&first, &second));
    }
    if x.rings || y.rings {
        return None;
    }
    super::tie(&first, &second, z.map(|z| z.start), before)
}

#[cfg(test)]
mod tests;
