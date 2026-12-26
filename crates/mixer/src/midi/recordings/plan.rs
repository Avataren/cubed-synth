//! What is known of a song's notes before it plays: which are the same note again, how long
//! each one's key is held, and which of them is the last of its kind.
//!
//! A [`Rehearsal`] listens while the song's events go through the synth once with nothing
//! sounding (`MidiSynth::rehearse`), and becomes a [`Plan`].

use std::collections::{HashMap, VecDeque};

use cubed_midi::CHANNELS;

use super::store::NONE;
use super::table::Patch;
use super::{TAKES, TOGETHER_SECONDS};
use crate::midi::strip::{Strip, MACROS};
use crate::midi::voice::NoteStart;

/// The key stays down as far as anybody knows.
pub(super) const FOREVER: u32 = u32::MAX;
/// How long a drum that nothing ends is watched for a controller that moves it.
const WATCHED_SECONDS: f32 = 1.0;
/// Steps of a macro's way in which a recording is another one.
const MACRO_STEPS: f32 = 50.0;
/// Notes are kept apart by the octave their length is in, from this one: all of a sound that dies
/// away under its key, and those that are over before a held one has come to its level.
const LENGTH_SECONDS: f32 = 0.2;
/// The notes that are listened to, five times as many as the longest song that was tried has: the
/// rest of a longer one is made as always.
const MOST_NOTES: usize = 1 << 16;

/// What a part's notes are to a recording.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct PartSound {
    /// Parts with the same one play the same patch in the same way and share recordings.
    pub sound: u16,
    pub patch: Patch,
}

/// The settings under which a note sounds as it does: with another one it is another sound.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Key {
    sound: u16,
    layer: u8,
    /// In cents: the key, its tuning and the channel's bend.
    pitch: i32,
    /// -1 for a macro that does nothing.
    macros: [i8; MACROS],
    /// The wheel's reach, and the changes to the program's own vibrato.
    vibrato: [i16; 4],
}

impl Key {
    /// The key of a note that starts on this strip now; `None` while a macro is on its way.
    pub(crate) fn of(part: &PartSound, note: &NoteStart, strip: &Strip) -> Option<Key> {
        let mut key = Key {
            sound: part.sound,
            layer: part.patch.layer(note.velocity),
            pitch: ((note.note + strip.pitch_now()) * 100.0).round() as i32,
            macros: [-1; MACROS],
            vibrato: strip.vibrato(),
        };
        for (m, lane) in strip.macros.iter().enumerate() {
            if part.patch.macros >> m & 1 == 0 {
                continue;
            }
            let (now, target) = lane.way();
            if (now - target).abs() > 0.5 / MACRO_STEPS {
                return None;
            }
            key.macros[m] = (target * MACRO_STEPS).round() as i8;
        }
        if key.macros[0] <= 0 {
            key.vibrato[0] = 0;
        }
        Some(key)
    }

    /// Whether a note that began under this key still sounds as it would. The pitch is not looked
    /// at.
    pub(crate) fn holds(&self, macros: u8, strip: &Strip) -> bool {
        let same = |m: usize| {
            let (_, target) = strip.macros[m].way();
            (target * MACRO_STEPS).round() as i8 == self.macros[m]
        };
        (0..MACROS).all(|m| macros >> m & 1 == 0 || same(m))
            && strip.vibrato()[1..] == self.vibrato[1..]
            && (self.macros[0] <= 0 || strip.vibrato()[0] == self.vibrato[0])
    }
}

/// What a note needs of a recording, in frames.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Need {
    /// Until its key comes up, pedals and all.
    pub gate: u32,
    /// Until it has surely been taken away: by the next strokes on its key, or by its group.
    pub until: u32,
    pub one_shot: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Note {
    pub group: u32,
    pub need: Need,
    /// How much a recording of this note is worth: another half more each step.
    pub worth: u8,
    /// Another one comes that a recording of this one could play.
    pub returns: bool,
    /// None of its group comes after it.
    pub last: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Group {
    pub key: Key,
    pub takes: u8,
}

/// A song's notes, by the number of the event that strikes each.
#[derive(Clone, Debug, Default)]
pub(super) struct Plan {
    notes: Vec<Note>,
    of_event: Vec<u32>,
    pub groups: Vec<Group>,
}

impl Plan {
    pub(super) fn note(&self, event: u32) -> Option<&Note> {
        let at = *self.of_event.get(event as usize)?;
        self.notes.get(at as usize)
    }
}

/// Whether a recording whose key came up after `gate` frames is one for a key that is down for
/// `wanted`: a fiftieth more or less is the same.
pub(super) fn is_near(gate: u32, wanted: u32) -> bool {
    gate.abs_diff(wanted) <= gate / 50 + 64
}

struct Heard {
    event: u32,
    key: u8,
    group: u8,
    part: PartSound,
    /// What it began under, for as long as that holds.
    under: Option<Key>,
    /// The channel's bend at its start.
    bend: f32,
    at: u64,
    gate: u32,
    until: u32,
    one_shot: bool,
}

/// Listens to a song that is played without a sound.
pub(crate) struct Rehearsal {
    rate: f32,
    /// The frame it is at, and the event.
    pub now: u64,
    pub event: Option<u32>,
    notes: Vec<Heard>,
    /// The notes of each channel whose keys are down or held by a pedal, and drums just struck.
    open: Vec<Vec<usize>>,
    /// Struck and in an exclusive group, by channel.
    grouped: Vec<Vec<usize>>,
    /// The latest strokes, by part and key.
    strokes: HashMap<(usize, u8), VecDeque<usize>>,
}

impl Rehearsal {
    pub(crate) fn new(rate: f32) -> Rehearsal {
        Rehearsal {
            rate,
            now: 0,
            event: None,
            notes: Vec::new(),
            open: vec![Vec::new(); CHANNELS],
            grouped: vec![Vec::new(); CHANNELS],
            strokes: HashMap::new(),
        }
    }

    /// There is no need to go on.
    pub(crate) fn is_full(&self) -> bool {
        self.notes.len() >= MOST_NOTES
    }

    fn since(&self, note: usize) -> u32 {
        u32::try_from(self.now - self.notes[note].at).unwrap_or(FOREVER)
    }

    fn end(&mut self, note: usize, seconds: f32) {
        let until = self
            .since(note)
            .saturating_add((seconds * self.rate) as u32);
        let note = &mut self.notes[note];
        note.until = note.until.min(until);
    }

    /// A note starts on a part. `strokes` is how many its key may have, and the seconds the oldest
    /// takes to go.
    pub(crate) fn start(
        &mut self,
        (index, part): (usize, &PartSound),
        channel: usize,
        note: &NoteStart,
        strip: &Strip,
        (strokes, seconds): (usize, f32),
    ) {
        let Some(event) = self.event.filter(|_| !self.is_full()) else {
            return;
        };
        let this = self.notes.len();
        let under = Key::of(part, note, strip);
        self.notes.push(Heard {
            event,
            key: note.key,
            group: note.group,
            part: *part,
            under: under.filter(|_| note.glide == 0.0 && part.patch.takes > 0),
            bend: strip.pitch_now(),
            at: self.now,
            gate: FOREVER,
            until: FOREVER,
            one_shot: note.one_shot,
        });
        self.open[channel].push(this);
        if note.group != 0 {
            self.grouped[channel].push(this);
        }
        let key = self.strokes.entry((index, note.key)).or_default();
        key.push_back(this);
        if key.len() > strokes {
            if let Some(oldest) = key.pop_front() {
                self.end(oldest, seconds);
            }
        }
    }

    /// Something of a channel's settings changed: a note that is held may not be what it was. (In
    /// one that is let go the change is not looked for: a wheel goes back to rest there.)
    pub(crate) fn changed(&mut self, channel: usize, strip: &Strip) {
        let watched = (WATCHED_SECONDS * self.rate) as u64;
        let (now, notes) = (self.now, &mut self.notes);
        self.open[channel].retain(|note| {
            let note = &mut notes[*note];
            let since = now - note.at;
            if since > note.until as u64 || (note.one_shot && since > watched) {
                return false;
            }
            let moved = (strip.pitch_now() - note.bend).abs() > 0.01;
            let (part, under) = (&note.part, note.under);
            note.under = under.filter(|key| !moved && key.holds(part.patch.macros, strip));
            true
        });
    }

    /// A key comes up, or the pedal that held it.
    pub(crate) fn release(&mut self, channel: usize, key: u8, shortest: u32) {
        let (now, notes) = (self.now, &mut self.notes);
        self.open[channel].retain(|note| {
            let note = &mut notes[*note];
            if note.key != key || note.one_shot {
                return true;
            }
            let gate = u32::try_from(now - note.at).unwrap_or(FOREVER);
            note.gate = gate.max(shortest);
            false
        });
    }

    /// Whether a key's note is held.
    pub(crate) fn holds(&self, channel: usize, key: u8) -> bool {
        let mut open = self.open[channel].iter().map(|note| &self.notes[*note]);
        open.any(|note| note.key == key && !note.one_shot)
    }

    /// A held note goes over to another key.
    pub(crate) fn slide(&mut self, channel: usize, from: u8, to: u8) {
        for note in &self.open[channel] {
            let note = &mut self.notes[*note];
            if note.key == from && !note.one_shot {
                note.key = to;
                note.under = None;
            }
        }
    }

    /// Aftertouch of a key.
    pub(crate) fn press(&mut self, channel: usize, key: u8) {
        for note in &self.open[channel] {
            let note = &mut self.notes[*note];
            if note.key == key {
                note.under = None;
            }
        }
    }

    /// A drum of an exclusive group is struck.
    pub(crate) fn choke(&mut self, channel: usize, group: u8, key: u8, seconds: f32) {
        let mut grouped = std::mem::take(&mut self.grouped[channel]);
        grouped.retain(|note| {
            let heard = &self.notes[*note];
            let cut = heard.group == group && heard.key != key;
            if cut {
                self.end(*note, seconds);
            }
            !cut
        });
        self.grouped[channel] = grouped;
    }

    /// Everything on a channel is silenced.
    pub(crate) fn silence(&mut self, channel: usize, seconds: f32) {
        for note in std::mem::take(&mut self.open[channel]) {
            self.end(note, seconds);
        }
    }

    /// How many of these notes, in order, start at once at most.
    fn together(&self, notes: &[usize]) -> u8 {
        let near = (TOGETHER_SECONDS * self.rate) as u64;
        let mut from = 0;
        let mut most = 1;
        for (i, note) in notes.iter().enumerate() {
            while self.notes[*note].at - self.notes[notes[from]].at > near {
                from += 1;
            }
            most = most.max(i - from + 1);
        }
        most.min(TAKES) as u8
    }

    /// What was heard, in order.
    pub(super) fn plan(self) -> Plan {
        let mut plan = Plan::default();
        let mut groups: HashMap<(Key, i32), Vec<usize>> = HashMap::new();
        let mut order = Vec::new();
        for (n, note) in self.notes.iter().enumerate() {
            let Some(key) = note.under else { continue };
            let octave = || {
                // (Until it is struck again under a pedal, if that is sooner.)
                let seconds = note.gate.min(note.until) as f32 / self.rate;
                (seconds.max(0.01) / LENGTH_SECONDS).log2().floor() as i32
            };
            let length = match (note.one_shot, note.part.patch.rings) {
                (true, _) => 0,
                (_, true) => octave(),
                (_, false) => octave().min(0),
            };
            let group = groups.entry((key, length)).or_default();
            if group.is_empty() {
                order.push((key, length));
            }
            group.push(n);
        }
        let events = self.notes.iter().map(|note| note.event as usize + 1).max();
        plan.of_event = vec![NONE; events.unwrap_or(0)];
        for under in order {
            let members = &groups[&under];
            let own = self.notes[members[0]].part.patch.takes.max(1);
            // (One more than a unison has players, or it would be the same pair each time.)
            let takes = match self.together(members) {
                1 => own,
                players => own.max(players + 1).min(TAKES as u8),
            };
            let group = plan.groups.len() as u32;
            plan.groups.push(Group {
                key: under.0,
                takes,
            });
            // A recording plays every note of the group that is not held for longer.
            let reach = |gate: u32| gate.saturating_add(gate / 50 + 64);
            let mut gates: Vec<u32> = members.iter().map(|n| self.notes[*n].gate).collect();
            gates.sort_unstable();
            let mut shortest = FOREVER;
            let mut comes = vec![false; members.len()];
            for (i, n) in members.iter().enumerate().rev() {
                let gate = self.notes[*n].gate;
                comes[i] = i + 1 < members.len() && shortest <= reach(gate);
                shortest = shortest.min(gate);
            }
            for (i, n) in members.iter().enumerate() {
                let note = &self.notes[*n];
                let uses = gates.partition_point(|gate| *gate <= reach(note.gate));
                let worth = 2.0 * (uses as f32 / takes as f32).log2() + 8.0;
                plan.of_event[note.event as usize] = plan.notes.len() as u32;
                plan.notes.push(Note {
                    group,
                    need: Need {
                        gate: note.gate,
                        until: note.until,
                        one_shot: note.one_shot,
                    },
                    worth: worth.round().clamp(1.0, 63.0) as u8,
                    returns: comes[i],
                    last: i + 1 == members.len(),
                });
            }
        }
        plan
    }
}
