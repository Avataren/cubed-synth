//! The notes, lanes and keys of a native song's tracks, block by block.
//!
//! The deck plays the [`SongPlay`] by the rows the sequencer started ([`RowSpans`]): a note
//! starts on the frame of its tick, a note on a row on the very frame a cell of that row does,
//! and it ends its length later in the clips' own time, whatever pattern is playing by then.
//! Each track's notes play on engines of its own ([`TrackEngine`]), and what comes out goes
//! through the track's strip like the sound of its cells.
//!
//! * **Going somewhere.** When the song starts, is sought, comes back by a loop or gets an
//!   engine it lacked, notes that are under way there start with what is left of them (but
//!   not drums). A loop's return, a stop and the end of the song let everything go.
//! * **Lanes** are read four times a block for the strips, and once for a parameter, which may
//!   go only so far in a block ([`cubed_dsp::catalog::automation_speed`]) while its engine
//!   sounds. Outside its pattern a lane leaves its target where it was without it.
//! * **An edit** replaces a track's clip in one piece. A note that sounds and is still there goes
//!   on with its new end, pitch and level; one that is gone, muted or somewhere else is let go;
//!   none is struck late.
//! * **Keys** by hand share the engines, and are heard on a muted track.
//! * **Cells on a drum kit** strike the kit's keys here too: the bank's engines play one patch.
//! * **Notes as a tab has them**, on strings, bent and slid, are played by `fingers`.
//! * **Recordings** ([`Tape`]) and the computer's input are heard by the patch of their track,
//!   whose voice is held open for them (`carrier`).
//!
//! Nothing in here allocates once it is built.

use std::sync::Arc;

use cubed_dsp::Beat;
use cubed_tracker::native::clip::{MAX_BEND, MAX_NOTE_LEN};
use cubed_tracker::native::tab::Play;
use cubed_tracker::native::{NativePlayer, Note, Strip, MAX_TRACKS};
use cubed_tracker::Loop;

use super::native_bank::{VoiceBank, BLOCK, SLOTS};
use super::native_chain::Chains;
use super::native_engine::TrackEngine;
use super::native_moves::TrackMoves;
use super::native_play::ways::Way;
use super::native_play::{ClipPlay, LaneTarget, LanesPlay, SongPlay};
use super::native_rows::{RowSpan, RowSpans, TICKS_PER_ROW};
use super::native_strips::TrackStrips;
use super::native_tape::{Sides, Tape};
use crate::midi::part::Claim;
use crate::midi::sends::peak;
use crate::midi::strip::MACROS;
use crate::midi::voice::{NoteStart, Pace, HELD};
use crate::midi::StripValues;

mod carrier;
pub(in crate::songs) mod fingers;
mod lines;

use fingers::{Cue, Due, Manner, Moving, Waiting, MOVING, WAITING};
use lines::Players;

const ROW: i64 = TICKS_PER_ROW as i64;
/// Lanes are read and strips set every so many frames.
const STEP: usize = 32;
/// Notes that wait for their end, the keys by hand included.
const SOUNDING: usize = 256;
/// Keys pressed and let go between two blocks.
const KEYS: usize = 256;
/// Strikes and levels of kit cells the sequencer is ahead with.
const CELLS: usize = 512;
/// Engines there is room for, and those that another has taken the place of and that fade out: an
/// update brings those of an instrument for all its tracks in one block.
const ENGINES: usize = 192;
const LEAVING: usize = MAX_TRACKS;
const LEAVE_SECONDS: f32 = 0.005;
/// How far back a note may have started that is looked for: the longest there is, over so many
/// patterns, and no more notes than this looked at.
const BACK_TICKS: i64 = MAX_NOTE_LEN as i64;
const BACK_ORDERS: usize = 64;
const BACK_NOTES: usize = 16_384;
/// The instruments a track may have played on the way (the last place is for all beyond them).
const BACK_SLOTS: usize = 32;
/// A frame that a tick falls on may be a rounding error before it: a lane that steps on the
/// tick of a note has stepped when the note starts. (A frame is 0.0002 of a tick at least.)
const NUDGE: f64 = 1e-5;
/// A note that an edit gives another pitch gets there in this time.
const RETUNE_SECONDS: f32 = 0.002;

/// Who holds a note.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum By {
    Clip,
    /// Somebody's hand.
    Key,
    /// The recordings of the track, or the computer's input: it is no note of its own, but the
    /// voice of the patch through which they are heard.
    Tape,
}

/// A note that was struck and has not been let go.
#[derive(Clone, Copy, Debug)]
struct Sounding {
    /// What the engine knows the note by.
    order: u64,
    by: By,
    track: u8,
    slot: u8,
    pitch: u8,
    velocity: u8,
    /// How much of the velocity the patch is told.
    touch: f32,
    /// The clip's note, and the pattern it is in.
    id: u32,
    pattern: u64,
    tick: u16,
    /// Where it started and ends on the clips' clock.
    at: i64,
    end: i64,
    /// A voice plays it. Of a mono patch that is the newest; the others are gone back to.
    on: bool,
    /// The key is up and the pedal holds the note.
    up: bool,
    /// The string it is on; 0: none is named.
    string: u8,
    /// What moves it has the same number ([`Moving`]); 0: nothing does.
    moving: u32,
}

#[derive(Clone, Copy, Debug)]
enum KeyEvent {
    On {
        slot: u8,
        pitch: u8,
        velocity: u8,
        touch: f32,
    },
    /// As a tab has it.
    Pluck {
        slot: u8,
        touch: f32,
        note: Note,
    },
    Off {
        pitch: u8,
    },
    Pedal(bool),
}

/// What cells do on a slot with a drum kit.
#[derive(Clone, Copy, Debug)]
pub(super) enum KitCell {
    Strike {
        pitch: u8,
        velocity: u8,
    },
    /// `Cxx` and the effects on it, 0-1.
    Level(f32),
    /// The volume column of a row without a note.
    Velocity(u8),
    Off,
}

#[derive(Clone, Copy, Debug)]
struct CellEvent {
    frame: u64,
    track: u8,
    slot: u8,
    what: KitCell,
}

/// The last note of a track's cells on a kit.
#[derive(Clone, Copy, Debug)]
struct CellNote {
    order: u64,
    slot: u8,
    pitch: u8,
    velocity: u8,
    level: f32,
}

/// What is set for a track by hand.
#[derive(Clone, Copy, Debug)]
struct Hands {
    /// The strip's faders, which its lanes go back to.
    strip: StripValues,
    /// The wheels; not a number: not in hand.
    bend: f32,
    macros: [f32; MACROS],
    pedal: bool,
}

/// A row, as far as it is in the block that is made.
#[derive(Clone, Copy, Debug)]
pub(super) struct Part {
    pub(super) row: RowSpan,
    /// Its frames of the block.
    pub(super) from: usize,
    pub(super) to: usize,
    /// It starts in the block.
    pub(super) starts: bool,
}

/// The rows of a block: with 128 frames and rows of 9.8 ms at the least, two.
#[derive(Clone, Copy, Default)]
pub(super) struct Rows {
    list: [Option<Part>; 3],
}

impl Rows {
    fn of(spans: &RowSpans, head: u64, end: Option<u64>, rate: f64) -> Rows {
        let mut rows = Rows::default();
        let stop = (head + BLOCK as u64).min(end.unwrap_or(u64::MAX));
        if stop <= head {
            return rows;
        }
        for (place, span) in rows.list.iter_mut().zip(spans.within(head, stop)) {
            let (from, to) = span.frames(rate);
            *place = Some(Part {
                row: *span,
                from: from.saturating_sub(head) as usize,
                to: (to.min(stop) - head) as usize,
                starts: from >= head,
            });
        }
        rows
    }

    pub(super) fn iter(&self) -> impl Iterator<Item = &Part> + '_ {
        self.list.iter().flatten()
    }

    pub(super) fn at(&self, frame: usize) -> Option<&Part> {
        self.iter().find(|p| p.from <= frame && frame < p.to)
    }
}

/// How much of a velocity a patch is told, from anybody.
fn share(touch: f32) -> f32 {
    if touch.is_finite() {
        touch.clamp(0.0, 1.0)
    } else {
        1.0
    }
}

/// The first tick of a row that is on or after a frame.
pub(super) fn first_tick(row: &RowSpan, frame: u64, rate: f64) -> i64 {
    let at = |tick: i64| row.frame_of(tick as f64, rate);
    let mut tick = row.tick_at(frame, rate).floor() as i64;
    while tick > 0 && at(tick - 1) >= frame {
        tick -= 1;
    }
    while tick < ROW && at(tick) < frame {
        tick += 1;
    }
    tick
}

/// What a block of the deck reads besides itself.
pub(super) struct Block<'a> {
    pub(super) head: u64,
    pub(super) spans: &'a RowSpans,
    /// The frame the song ends at.
    pub(super) end: Option<u64>,
    /// The sequencer, for the order list and the loop.
    pub(super) sequencer: &'a NativePlayer,
    pub(super) strips: &'a mut TrackStrips,
    pub(super) bank: &'a mut VoiceBank,
}

/// A note to strike.
#[derive(Clone, Copy)]
struct Hit {
    track: usize,
    slot: u8,
    pitch: u8,
    velocity: u8,
    touch: f32,
    frame: usize,
    live: bool,
    /// It may slide from the key before.
    slides: bool,
    /// How the hands do it.
    manner: Manner,
}

/// See the module docs.
pub(super) struct Deck {
    rate: f64,
    pace: Pace,
    play: SongPlay,
    engines: Vec<Box<TrackEngine>>,
    /// Where an engine is by track and slot, one more than its place; 0 is none. And the
    /// places of each track's.
    index: Vec<u16>,
    of_track: Vec<Vec<u16>>,
    /// Engines another stands in for, and how much is left of them.
    leaving: Vec<(Box<TrackEngine>, f32)>,
    sounding: Vec<Sounding>,
    /// Those among them that a finger moves, how many there have been, and notes that are
    /// struck later than their place.
    moving: Vec<Moving>,
    moves: u32,
    waiting: Vec<Waiting>,
    order: u64,
    keys: Vec<(u8, KeyEvent)>,
    cells: Vec<CellEvent>,
    cell_notes: [Option<CellNote>; MAX_TRACKS],
    hands: [Hands; MAX_TRACKS],
    /// The tracks that lanes or hands had something of in the last block.
    ruled: u32,
    /// The tracks whose notes are to be held against their clips again.
    recheck: u32,
    /// The tracks on which what rings on ends.
    hush: u32,
    /// Everything of the clips is to be let go, and what is under way to be started.
    let_go: bool,
    seek: bool,
    note_limit: usize,
    /// What was recorded.
    tape: Tape,
    players: Players,
}

impl Deck {
    pub(super) fn new(play: SongPlay, rate: f32, note_limit: usize) -> Deck {
        let hands = Hands {
            strip: StripValues::default(),
            bend: f32::NAN,
            macros: [f32::NAN; MACROS],
            pedal: false,
        };
        Deck {
            rate: rate as f64,
            pace: Pace::new(rate),
            play,
            engines: Vec::with_capacity(ENGINES),
            index: vec![0; MAX_TRACKS * (SLOTS + 1)],
            of_track: (0..MAX_TRACKS).map(|_| Vec::with_capacity(SLOTS)).collect(),
            leaving: Vec::with_capacity(LEAVING),
            sounding: Vec::with_capacity(SOUNDING),
            moving: Vec::with_capacity(MOVING),
            moves: 0,
            waiting: Vec::with_capacity(WAITING),
            order: 0,
            keys: Vec::with_capacity(KEYS),
            cells: Vec::with_capacity(CELLS),
            cell_notes: [None; MAX_TRACKS],
            hands: [hands; MAX_TRACKS],
            ruled: 0,
            recheck: 0,
            hush: 0,
            let_go: false,
            seek: true,
            note_limit: note_limit.max(1),
            tape: Tape::new(rate),
            players: Players::new(),
        }
    }

    /// Whether there is nothing it would ever do as the song is.
    pub(super) fn is_empty(&self) -> bool {
        let tracks = self.play.patterns.iter().flat_map(|p| p.tracks.iter());
        self.engines.is_empty()
            && self.tape.is_empty()
            && tracks
                .clone()
                .all(|t| t.clip.is_none() && t.lanes.is_none())
    }

    pub(super) fn play(&self) -> &SongPlay {
        &self.play
    }

    pub(super) fn play_mut(&mut self) -> &mut SongPlay {
        &mut self.play
    }

    pub(super) fn engines(&self) -> impl Iterator<Item = &TrackEngine> {
        self.engines.iter().map(|e| &**e)
    }

    pub(super) fn set_note_limit(&mut self, limit: usize) {
        self.note_limit = limit.max(1);
    }

    /// Notes that sound, those that fade out left aside.
    pub(super) fn notes(&self) -> usize {
        let parts = self.engines.iter().flat_map(|e| &e.parts);
        parts
            .filter(|s| s.part.is_awake())
            .map(|s| s.part.sounding())
            .sum()
    }

    /// The tracks that have an engine awake, a bit each: their strips are read.
    pub(super) fn awake_tracks(&self) -> u32 {
        self.tracks_of(TrackEngine::is_awake)
    }

    /// Those among them that something was heard of in the last block.
    pub(super) fn sounding_tracks(&self) -> u32 {
        self.tracks_of(TrackEngine::is_heard)
    }

    fn tracks_of(&self, which: impl Fn(&TrackEngine) -> bool) -> u32 {
        let engines = self.engines.iter().filter(|e| which(e));
        // (One that has faded out may wait long to be fetched.)
        let leaving = self.leaving.iter().filter(|(_, left)| *left > 0.0);
        let leaving = leaving.map(|(e, _)| e);
        engines
            .chain(leaving)
            .fold(0, |mask, e| mask | 1 << e.track)
    }

    /// The tracks a key is held on by hand, and those the computer's input goes through.
    pub(super) fn live_tracks(&self) -> u32 {
        let keys = self.sounding.iter().filter(|s| s.by == By::Key);
        let keys = keys.fold(0, |mask, s| mask | 1 << s.track);
        (0..MAX_TRACKS)
            .filter(|t| self.tape.is_monitored(*t))
            .fold(keys, |mask, t| mask | 1 << t)
    }

    fn engine_at(&self, track: usize, slot: u8) -> Option<usize> {
        let at = track * (SLOTS + 1) + slot as usize;
        let place = *self.index.get(at).filter(|_| slot as usize <= SLOTS)?;
        (place != 0).then(|| place as usize - 1)
    }

    pub(super) fn has_engine(&self, track: usize, slot: u8) -> bool {
        self.engine_at(track, slot).is_some()
    }

    // ----- the transport ----------------------------------------------------

    /// The song starts, or goes on somewhere else, with the next block.
    pub(super) fn restart(&mut self, head: u64) {
        self.stop(head);
        self.seek = true;
        for engine in &mut self.engines {
            engine.reset_macros(head);
        }
    }

    /// Everything of the song is let go of with the next block.
    pub(super) fn stop(&mut self, head: u64) {
        self.cancel_from(head);
        self.let_go = true;
        self.seek = false;
    }

    /// Drops what the sequencer was ahead with.
    pub(super) fn cancel_from(&mut self, frame: u64) {
        self.cells.retain(|c| c.frame < frame);
        for lane in self.engines.iter_mut().flat_map(|e| &mut e.macros) {
            lane.cancel_from(frame);
        }
    }

    /// The clips are held against the notes that sound with the next block.
    pub(super) fn recheck(&mut self, tracks: u32) {
        self.recheck |= tracks;
    }

    /// What rings on of these tracks ends with the next block.
    pub(super) fn hush(&mut self, tracks: u32) {
        self.hush |= tracks;
    }

    // ----- by hand ----------------------------------------------------------

    pub(super) fn set_strip(&mut self, track: usize, strip: &Strip) {
        let held = |x: f32, least: f32, most: f32, rest: f32| {
            if x.is_finite() {
                x.clamp(least, most)
            } else {
                rest
            }
        };
        if let Some(hands) = self.hands.get_mut(track) {
            hands.strip = StripValues {
                volume: held(strip.volume, 0.0, 2.0, 1.0),
                pan: held(strip.pan, -1.0, 1.0, 0.0),
                reverb: held(strip.reverb, 0.0, 1.0, 0.0),
                chorus: held(strip.chorus, 0.0, 1.0, 0.0),
                ..StripValues::default()
            };
            self.ruled |= 1 << track;
        }
    }

    /// Whether a track's faders are where an untouched track has them.
    pub(super) fn is_at_rest(&self) -> bool {
        let rest = StripValues::default();
        self.hands.iter().all(|h| h.strip == rest)
    }

    fn key(&mut self, track: usize, event: KeyEvent) {
        if track >= MAX_TRACKS {
            return;
        }
        if self.keys.len() < KEYS {
            self.keys.push((track as u8, event));
        } else if !matches!(event, KeyEvent::On { .. } | KeyEvent::Pluck { .. }) {
            // More than anybody plays in 3 ms: rather no note than one that never ends.
            self.keys.clear();
            for track in 0..MAX_TRACKS {
                self.keys
                    .push((track as u8, KeyEvent::Off { pitch: u8::MAX }));
                self.keys.push((track as u8, KeyEvent::Pedal(false)));
            }
        }
    }

    pub(super) fn key_on(&mut self, track: usize, slot: u8, pitch: u8, velocity: u8, touch: f32) {
        let on = KeyEvent::On {
            slot,
            pitch: pitch.min(127),
            velocity: velocity.clamp(1, 127),
            touch: share(touch),
        };
        self.key(track, on);
    }

    /// A key that says how it is played, for as long as the note is (0: until it is let go of).
    pub(super) fn pluck(&mut self, track: usize, slot: u8, touch: f32, note: Note) {
        let note = Note {
            tick: 0,
            pitch: note.pitch.min(127),
            vel: note.vel.clamp(1, 127),
            mute: false,
            play: Play {
                late: 0,
                ..note.play
            },
            ..note
        };
        let touch = share(touch);
        self.key(track, KeyEvent::Pluck { slot, touch, note });
    }

    /// Lets go of a key, or of all with a pitch past 127.
    pub(super) fn key_off(&mut self, track: usize, pitch: u8) {
        self.key(track, KeyEvent::Off { pitch });
    }

    pub(super) fn set_pedal(&mut self, track: usize, down: bool) {
        self.key(track, KeyEvent::Pedal(down));
    }

    /// The pitch wheel in semitones; not a number gives it back to the lane.
    pub(super) fn set_bend(&mut self, track: usize, semitones: f32) {
        if let Some(hands) = self.hands.get_mut(track) {
            hands.bend = semitones.clamp(-MAX_BEND, MAX_BEND);
        }
    }

    pub(super) fn set_macro(&mut self, track: usize, index: usize, value: f32) {
        if let Some(hands) = self.hands.get_mut(track) {
            if let Some(held) = hands.macros.get_mut(index) {
                *held = value.clamp(0.0, 1.0);
            }
        }
    }

    /// An edit by hand of an instrument's patch, on every track that has it. True if one has.
    pub(super) fn edit(&mut self, head: u64, slot: u8, edit: cubed_dsp::live::ParamEdit) -> bool {
        let mut any = false;
        for engine in self.engines.iter_mut().filter(|e| e.slot == slot) {
            engine.edit(head, edit);
            any = true;
        }
        any
    }

    /// Plays a key of an instrument that has no engine but for a track's; false if there is
    /// none with that key. `frames`: how long, 0 until [`preview_off`](Self::preview_off).
    pub(super) fn preview_on(&mut self, slot: u8, pitch: u8, velocity: u8, frames: u64) -> bool {
        self.preview_off();
        let mut all = self.engines.iter();
        // (The one voice that recordings are heard through is no place to try a key.)
        let taken = |e: &TrackEngine| self.is_carried(e.track as usize, e.slot);
        let Some(e) = all.position(|e| e.slot == slot && e.has_key(pitch) && !taken(e)) else {
            return false;
        };
        let Some(strike) = self.engines[e].strike(pitch, velocity, 1.0) else {
            return false;
        };
        let start = NoteStart {
            preview: true,
            gate: match frames {
                0 => HELD,
                frames => frames.min(HELD as u64 - 1) as u32,
            },
            ..strike.start
        };
        self.begin(e, strike.part, start, 0);
        true
    }

    pub(super) fn preview_off(&mut self) {
        let Deck { engines, pace, .. } = self;
        for engine in engines {
            for sound in &mut engine.parts {
                sound.part.release_preview(0, &engine.strip, pace);
            }
        }
    }

    /// How loud the previewed key is, if one sounds.
    pub(super) fn preview(&self) -> Option<f32> {
        let parts = self.engines.iter().flat_map(|e| &e.parts);
        parts.filter_map(|s| s.part.preview()).reduce(f32::max)
    }

    // ----- blocks and engines put in ----------------------------------------

    /// Puts an engine in, in the place of the one for the same track and slot. Sounds the two
    /// have in common play on with their notes. Gives back an engine that is out of use, if
    /// there is one: the old one, or this if there is no room for it.
    pub(super) fn attach(&mut self, mut engine: Box<TrackEngine>) -> Option<Box<TrackEngine>> {
        let (track, slot) = (engine.track as usize, engine.slot);
        if track >= MAX_TRACKS || slot as usize > SLOTS {
            return Some(engine);
        }
        self.give_to(&mut engine);
        let Some(e) = self.engine_at(track, slot) else {
            if self.engines.len() == self.engines.capacity() {
                return Some(engine);
            }
            self.engines.push(engine);
            let place = self.engines.len() as u16;
            self.index[track * (SLOTS + 1) + slot as usize] = place;
            self.of_track[track].push(place - 1);
            return self.spent();
        };
        let all = engine.adopt(&mut self.engines[e]);
        let old = std::mem::replace(&mut self.engines[e], engine);
        if all {
            return Some(old);
        }
        // Its notes fade; on the new one they start again, those of clips by being under way.
        let mut i = 0;
        while i < self.sounding.len() {
            let s = self.sounding[i];
            let ours = (s.track as usize, s.slot) == (track, slot);
            let parts = &self.engines[e].parts;
            if !ours || parts.iter().any(|p| p.part.holds(s.order)) {
                i += 1;
                continue;
            }
            self.forget(i);
            // (One that was let go since the last block, too, has been let go.)
            let off = |(t, event): &(u8, KeyEvent)| {
                *t as usize == track
                    && matches!(event, KeyEvent::Off { pitch } if *pitch == s.pitch || *pitch > 127)
            };
            if s.by == By::Key && !s.up && !self.keys.iter().any(off) {
                self.key_on(track, slot, s.pitch, s.velocity, s.touch);
            }
        }
        let out = if self.leaving.len() == LEAVING {
            Some(self.leaving.remove(0).0)
        } else {
            self.spent()
        };
        self.leaving.push((old, 1.0));
        out
    }

    /// An engine that has faded out, to be freed elsewhere.
    pub(super) fn spent(&mut self) -> Option<Box<TrackEngine>> {
        let done = self.leaving.iter().position(|(_, left)| *left <= 0.0)?;
        Some(self.leaving.remove(done).0)
    }

    /// The tracks are at other places, and their engines, notes and levels with them. Those of a
    /// track that is gone fade out. For a [`swap_play`](Self::swap_play) in the same block.
    pub(super) fn move_tracks(&mut self, moves: &TrackMoves) {
        for i in (0..self.sounding.len()).rev() {
            match moves.is_gone(self.sounding[i].track) {
                true => self.forget(i),
                false => self.sounding[i].track = moves.to(self.sounding[i].track),
            }
        }
        self.move_waiting(moves);
        self.players.move_tracks(moves);
        self.cells.retain(|c| !moves.is_gone(c.track));
        for cell in &mut self.cells {
            cell.track = moves.to(cell.track);
        }
        moves.sort(&mut self.cell_notes);
        for t in (0..MAX_TRACKS).filter(|t| moves.left_over() >> t & 1 == 1) {
            self.cell_notes[t] = None;
        }
        // (Wheels and pedals are in somebody's hands, who knows the places of now.)
        let mut strips = self.hands.map(|hands| hands.strip);
        moves.sort(&mut strips);
        for (hands, strip) in self.hands.iter_mut().zip(strips) {
            hands.strip = strip;
        }
        self.ruled = moves.mask(self.ruled);
        self.tape.move_tracks(moves);
        for (engine, _) in &mut self.leaving {
            engine.track = moves.to(engine.track);
        }
        let mut e = 0;
        while e < self.engines.len() {
            let track = self.engines[e].track;
            self.engines[e].track = moves.to(track);
            if moves.is_gone(track) {
                if self.leaving.len() < LEAVING {
                    self.leaving.push((self.engines.swap_remove(e), 1.0));
                    continue;
                }
                // (It has to stay, and nobody knows its notes any more: they end now.)
                let engine = &mut self.engines[e];
                for sound in &mut engine.parts {
                    sound.part.silence(0, &engine.strip, &self.pace);
                }
            }
            e += 1;
        }
        self.index.fill(0);
        self.of_track.iter_mut().for_each(Vec::clear);
        for (e, engine) in self.engines.iter().enumerate() {
            let track = engine.track as usize;
            self.index[track * (SLOTS + 1) + engine.slot as usize] = e as u16 + 1;
            self.of_track[track].push(e as u16);
        }
    }

    /// Replaces everything that is played by pattern; the old comes back. With `keep`, patterns
    /// that were there before keep the blocks they have.
    pub(super) fn swap_play(&mut self, mut play: SongPlay, keep: bool) -> SongPlay {
        if keep {
            play.keep_blocks_of(&mut self.play);
        }
        self.recheck = u32::MAX;
        std::mem::replace(&mut self.play, play)
    }

    /// What the cells of a track do on a slot with a kit.
    pub(super) fn cell(&mut self, frame: u64, track: usize, slot: u8, what: KitCell) {
        if track < MAX_TRACKS && self.cells.len() < CELLS {
            self.cells.push(CellEvent {
                frame,
                track: track as u8,
                slot,
                what,
            });
        }
    }

    /// The macros of a slot's engines, for an `Mxx` of a cell.
    pub(super) fn macros_of(
        &mut self,
        slot: u8,
        m: usize,
    ) -> impl Iterator<Item = &mut super::native_lane::Lane<16>> {
        let engines = self.engines.iter_mut().filter(move |e| e.slot == slot);
        engines.filter_map(move |e| e.macros.get_mut(m))
    }

    // ----- a block ----------------------------------------------------------

    /// Does everything that happens in the block, up to rendering it: strikes and lets go,
    /// sets the strips and the parameters.
    pub(super) fn prepare(&mut self, block: &mut Block) {
        let rows = Rows::of(block.spans, block.head, block.end, self.rate);
        let audible = block.bank.audible();
        for engine in &mut self.engines {
            engine.strip.set_audible(audible >> engine.track & 1 == 1);
        }
        self.run_tape(&rows, block);
        for track in 0..MAX_TRACKS {
            self.track(track, &rows, block);
        }
        self.keys.clear();
        self.recheck = 0;
        self.hush = 0;
        self.let_go = false;
        if rows.iter().next().is_some() {
            self.seek = false;
        }
        let until = block.head + BLOCK as u64;
        self.cells.retain(|c| c.frame >= until);
        if !self.moving.is_empty() {
            self.age_moving();
        }
        self.players.next_block();
        self.params(&rows, block);
    }

    fn lanes(&self, part: &Part, track: usize) -> Option<&Arc<LanesPlay>> {
        let track = self.play.track(part.row.pattern as usize, track)?;
        track.lanes.as_ref()
    }

    fn clip(&self, part: &Part, track: usize) -> Option<&Arc<ClipPlay>> {
        let track = self.play.track(part.row.pattern as usize, track)?;
        track.clip.as_ref()
    }

    fn track(&mut self, t: usize, rows: &Rows, block: &mut Block) {
        let bit = 1u32 << t;
        let hands = &self.hands[t];
        let lanes = rows.iter().any(|p| self.lanes(p, t).is_some())
            || !hands.bend.is_nan()
            || hands.macros.iter().any(|m| !m.is_nan());
        let engines = !self.of_track[t].is_empty();
        if !lanes && !engines && self.ruled & bit == 0 {
            return;
        }
        self.ruled = (self.ruled & !bit) | ((lanes as u32) << t);
        // The strips are written and set up to here.
        let mut at = 0;
        self.steer(t, 0, rows, block);
        if engines {
            if !self.moving.is_empty() {
                self.guide_track(t, rows, block.head);
            }
            if self.let_go || block.end.is_some_and(|end| end <= block.head) {
                self.release_clips(t, 0);
            }
            if self.recheck & bit != 0 {
                self.hold_against_clip(t, rows, block);
                self.look_again(t, rows, block);
            }
            if self.hush & bit != 0 {
                self.hush_track(t);
            }
            self.expect(t, 0, rows, block.head);
            self.wait_for_hands(t);
            self.carry(t, block.strips);
            self.keys_of(t, rows, block);
            self.fresh_engines(t, rows, block);
            self.cells_of(t, &mut at, rows, block);
            for part in rows.iter() {
                self.events(t, part, &mut at, rows, block);
            }
            let end = block.end.map(|end| end.saturating_sub(block.head));
            if let Some(end) = end.filter(|end| (1..BLOCK as u64).contains(end)) {
                self.steer_to(t, end as usize, &mut at, rows, block);
                self.release_clips(t, end as usize);
            }
        }
        self.steer_to(t, BLOCK - 1, &mut at, rows, block);
    }

    /// Reads the lanes at every step up to a frame.
    fn steer_to(&mut self, t: usize, frame: usize, at: &mut usize, rows: &Rows, block: &mut Block) {
        while *at + STEP <= frame {
            *at += STEP;
            self.steer(t, *at, rows, block);
        }
    }

    /// Writes the track's strip and its engines' up to a frame and says where they go from
    /// there.
    fn steer(&mut self, t: usize, frame: usize, rows: &Rows, block: &mut Block) {
        block.strips.fill(t, frame);
        let hands = &self.hands[t];
        let mut values = hands.strip;
        // A number: a lane or a hand has it.
        let mut macros = [f32::NAN; MACROS];
        let at = block.head + frame as u64;
        if let Some(part) = rows.at(frame) {
            if let Some(lanes) = self.lanes(part, t) {
                let row = part.row.row as f64 * ROW as f64;
                let tick = row + part.row.tick_at(at, self.rate) + NUDGE;
                for lane in lanes.list.iter() {
                    let place = match lane.target {
                        LaneTarget::Volume => &mut values.volume,
                        LaneTarget::Pan => &mut values.pan,
                        LaneTarget::Pitch => &mut values.pitch,
                        LaneTarget::Macro(m) => &mut macros[m as usize & 3],
                        LaneTarget::Reverb => &mut values.reverb,
                        LaneTarget::Chorus => &mut values.chorus,
                        LaneTarget::Param(_) => continue,
                    };
                    *place = lane.at(tick);
                }
            }
        }
        if !hands.bend.is_nan() {
            values.pitch = hands.bend;
        }
        for (value, hand) in macros.iter_mut().zip(hands.macros) {
            if !hand.is_nan() {
                *value = hand;
            }
        }
        block.strips.steer(t, &values, macros);
        for &e in &self.of_track[t] {
            let engine = &mut self.engines[e as usize];
            values.macros = engine.base_macros(at);
            for (value, ruled) in values.macros.iter_mut().zip(macros) {
                if !ruled.is_nan() {
                    *value = ruled;
                }
            }
            engine.set(frame, &values);
        }
    }

    /// Lets go of every note of the track's clips, and of its cells on kits.
    fn release_clips(&mut self, t: usize, frame: usize) {
        let ours = |s: &Sounding| s.track as usize == t && s.by == By::Clip;
        self.drop_waiting(t);
        self.stop_line(t);
        // (Those that wait first: nothing is gone back to that ends as well.)
        for i in (0..self.sounding.len()).rev() {
            if ours(&self.sounding[i]) && !self.sounding[i].on {
                self.forget(i);
            }
        }
        while let Some(i) = self.sounding.iter().position(ours) {
            self.end(i, frame);
        }
        if let Some(note) = self.cell_notes[t].take() {
            self.release_voice(t, note.slot, note.order, frame);
        }
    }

    /// Gives the voice of a note to the newest of those that wait, as when a key of a mono
    /// patch is let go; false if none does.
    fn hand_over(&mut self, i: usize, frame: usize, waits: impl Fn(&Sounding) -> bool) -> bool {
        let s = self.sounding[i];
        let Some(back) = self.sounding.iter().rposition(waits) else {
            return false;
        };
        let to = self.sounding[back];
        let Some(e) = self.engine_at(s.track as usize, s.slot) else {
            return false;
        };
        let engine = &mut self.engines[e];
        let Some(mut strike) = engine.strike(to.pitch, to.velocity, to.touch) else {
            return false;
        };
        engine.strip.fill(frame);
        engine.glide_from(s.pitch, &mut strike.start, &self.pace);
        strike.start.live = to.by == By::Key;
        strike.start.string = to.string;
        engine.last_key = Some(to.pitch);
        let part = &mut engine.parts[strike.part].part;
        // (The level stays that of the note it is.)
        let went = part.slide_note(
            s.order,
            &strike.start,
            None,
            frame,
            &engine.strip,
            &self.pace,
        );
        if went {
            self.sounding[back].order = s.order;
            self.sounding[back].on = true;
        }
        went
    }

    fn release_voice(&mut self, t: usize, slot: u8, order: u64, frame: usize) {
        if let Some(e) = self.engine_at(t, slot) {
            let engine = &mut self.engines[e];
            engine.strip.fill(frame);
            for sound in &mut engine.parts {
                sound
                    .part
                    .release_note(order, frame, &engine.strip, &self.pace);
            }
        }
    }

    /// A note is over: its voice is let go, or goes back to the note a mono patch had before.
    fn end(&mut self, i: usize, frame: usize) {
        let s = self.sounding[i];
        let waits =
            |o: &Sounding| !o.on && (o.track, o.slot) == (s.track, s.slot) && o.by != By::Tape;
        if s.on && !self.hand_over(i, frame, waits) && !self.hand_back(i) {
            self.release_voice(s.track as usize, s.slot, s.order, frame);
        }
        self.forget(i);
    }

    /// Everything the row has for the track's notes in the block.
    fn events(&mut self, t: usize, part: &Part, at: &mut usize, rows: &Rows, block: &mut Block) {
        let (row, head) = (part.row, block.head);
        if part.starts && (row.wrap || self.seek) {
            self.steer_to(t, part.from, at, rows, block);
            if row.wrap {
                self.release_clips(t, part.from);
            }
            self.cover(t, None, 0, part.from, &row, rows, block);
        }
        if row.held {
            return;
        }
        let from = first_tick(&row, head + part.from as u64, self.rate);
        let to = first_tick(&row, head + part.to as u64, self.rate);
        if from == to {
            return;
        }
        let clip = self.clip(part, t).cloned();
        let notes = clip.as_deref().map_or(&[][..], |clip| &clip.notes);
        let (slot, touch) = clip.as_deref().map_or((0, 1.0), |c| (c.slot, c.touch));
        let says = |n: usize| clip.as_deref().is_some_and(|c| c.says(n));
        let row_tick = row.row as i64 * ROW;
        let place = |tick: i64| notes.partition_point(|n| (n.tick as i64) < row_tick + tick);
        let clock = row.clock as i64;
        let pattern = self.play.patterns.get(row.pattern as usize);
        let key = pattern.map_or(0, |p| p.key);
        let (first, over) = (place(from), place(to));
        for n in first..=over {
            let note = notes.get(n).filter(|_| n < over);
            let tick = note.map_or(to, |n| n.tick as i64 - row_tick);
            let note = note.filter(|n| !n.mute);
            if let Some(note) = note.filter(|_| says(n)) {
                self.hold_string(t, note, clock + tick);
            }
            // What ends first; at the same tick too.
            let last = clock + tick + (n < over) as i64;
            while let Some((due, what)) = self.next_due(t, last) {
                let tick = (due - clock).max(from);
                let frame = (row.frame_of(tick as f64, self.rate) - head) as usize;
                self.steer_to(t, frame, at, rows, block);
                if !matches!(what, Due::End(_)) && frame > *at {
                    self.steer(t, frame, rows, block);
                }
                match what {
                    Due::End(i) => self.end(i, frame),
                    Due::Late(i) => self.strike_late(i, frame, rows, block),
                    Due::Again(i) => {
                        self.strike_again(i, frame);
                        self.guide(i, rows, head);
                    }
                }
            }
            let Some(note) = note else {
                continue;
            };
            let frame = (row.frame_of(tick as f64, self.rate) - head) as usize;
            self.steer_to(t, frame, at, rows, block);
            if frame > *at {
                // The lanes as they are at the note, which is what it starts with.
                self.steer(t, frame, rows, block);
            }
            if says(n) {
                let cue = Cue {
                    by: By::Clip,
                    note: *note,
                    way: self.way(t, row.order as usize, n, block.sequencer),
                    slot,
                    touch,
                    pattern: key,
                    place: clock + tick,
                };
                self.cue(t, cue, frame, rows, block);
                continue;
            }
            let voice = (slot, touch);
            let at = clock + tick;
            let order = self.play_note(t, voice, note, key, at, frame, true, block.strips);
            if let Some(order) = order {
                self.look_ahead(t, order, (row.order as usize, n), frame, rows, block);
            }
        }
    }

    /// The note of the track's clips that ends first before a time of the clock.
    fn next_end(&self, t: usize, before: i64) -> Option<usize> {
        let ours = |(_, s): &(usize, &Sounding)| {
            s.track as usize == t && s.by == By::Clip && s.end < before
        };
        let notes = self.sounding.iter().enumerate().filter(ours);
        notes.min_by_key(|(_, s)| s.end).map(|(i, _)| i)
    }

    /// Strikes a note of a clip that starts, or started, at a time of the clock: its number, if
    /// something has to end it. `slot`, `touch`: the clip's.
    #[allow(clippy::too_many_arguments)]
    fn play_note(
        &mut self,
        t: usize,
        (slot, touch): (u8, f32),
        note: &Note,
        pattern: u64,
        at: i64,
        frame: usize,
        slides: bool,
        strips: &mut TrackStrips,
    ) -> Option<u64> {
        let hit = Hit {
            track: t,
            slot,
            pitch: note.pitch,
            velocity: note.vel,
            touch,
            frame,
            live: false,
            slides,
            manner: Manner::PLAIN,
        };
        let joined = slides.then(|| self.go_on_in_line(&hit, at, strips));
        let order = joined.flatten().or_else(|| self.strike(&hit, strips))?;
        self.remember(Sounding {
            order,
            by: By::Clip,
            track: t as u8,
            slot,
            pitch: note.pitch,
            velocity: note.vel,
            touch,
            id: note.id,
            pattern,
            tick: note.tick,
            at,
            end: at + note.len as i64,
            on: true,
            up: false,
            string: 0,
            moving: 0,
        });
        Some(order)
    }

    fn remember(&mut self, note: Sounding) {
        if self.sounding.len() == SOUNDING {
            // Far more than there are voices: the oldest has none any more.
            let oldest = self.sounding.iter().position(|s| s.by != By::Tape);
            self.end(oldest.unwrap_or(0), 0);
        }
        self.sounding.push(note);
    }

    /// Strikes a key. The number of the note if something has to end it.
    fn strike(&mut self, hit: &Hit, strips: &mut TrackStrips) -> Option<u64> {
        let e = self.engine_at(hit.track, hit.slot)?;
        let mut strike = self.engines[e].strike(hit.pitch, hit.velocity, hit.touch)?;
        strike.start.live = hit.live;
        let string = hit.manner.string;
        (strike.start.string, strike.start.touch) = (string, hit.manner.touch);
        strike.start.away = hit.manner.away;
        strike.start.level *= hit.manner.level;
        strike.start.velocity *= hit.manner.force;
        if string != 0 {
            self.stop_string(hit.track, string, hit.frame);
        }
        // A key sounds once.
        let same = |s: &Sounding| {
            (s.track as usize, s.slot, s.pitch) == (hit.track, hit.slot, hit.pitch)
                && s.by != By::Tape
                && string == 0
        };
        let carried = self.is_carried(hit.track, hit.slot);
        while let Some(i) = self.sounding.iter().position(same) {
            if carried && self.sounding[i].on && self.hand_back(i) {
                // (The voice stays open.)
            } else if self.sounding[i].on {
                self.release_voice(hit.track, hit.slot, self.sounding[i].order, hit.frame);
            }
            self.forget(i);
        }
        let engine = &mut self.engines[e];
        engine.strip.fill(hit.frame);
        let before = engine.last_key.replace(hit.pitch);
        let held = self
            .sounding
            .iter()
            .rposition(|s| s.on && (s.track as usize, s.slot) == (hit.track, hit.slot));
        let glides = hit.slides && string == 0 && engine.glides(held.is_some());
        if let Some(from) = before.filter(|_| glides) {
            engine.glide_from(from, &mut strike.start, &self.pace);
        }
        // (Each string is a voice of its own.)
        if engine.is_mono() && string == 0 {
            if let Some(held) = held {
                let order = self.sounding[held].order;
                // (What is heard through the voice does not get louder by a key.)
                let level = (!carried).then_some(strike.start.level);
                self.sounding[held].on = false;
                let legato = engine.is_legato();
                let part = &mut engine.parts[strike.part].part;
                if legato
                    && part.slide_note(
                        order,
                        &strike.start,
                        level,
                        hit.frame,
                        &engine.strip,
                        &self.pace,
                    )
                {
                    return Some(order);
                }
            }
            let part = &mut engine.parts[strike.part].part;
            part.cut_open(hit.frame, &engine.strip, &self.pace);
        }
        if strike.start.group != 0 {
            for sound in &mut engine.parts {
                sound.part.choke(
                    strike.start.group,
                    hit.pitch,
                    hit.frame,
                    &engine.strip,
                    &self.pace,
                );
            }
        }
        strips.wake(hit.track);
        let order = self.begin(e, strike.part, strike.start, hit.frame);
        (!strike.start.one_shot).then_some(order)
    }

    fn begin(&mut self, e: usize, part: usize, start: NoteStart, frame: usize) -> u64 {
        if self.notes() >= self.note_limit {
            self.make_room(frame);
        }
        self.order += 1;
        let engine = &mut self.engines[e];
        let part = &mut engine.parts[part].part;
        part.start(frame, start, self.order, &engine.strip, &self.pace);
        // From here on its strip glides.
        engine.strip.idle = false;
        self.order
    }

    /// Fades out the voice that would be missed least.
    fn make_room(&mut self, frame: usize) {
        let mut least: Option<(usize, usize, usize, Claim)> = None;
        for (e, engine) in self.engines.iter().enumerate() {
            for (p, sound) in engine.parts.iter().enumerate() {
                let claim = Some(&sound.part).filter(|p| p.is_awake());
                let claim = claim.and_then(|p| p.least_missed(&engine.strip, &self.pace));
                let Some((v, claim)) = claim else {
                    continue;
                };
                let less = |(_, _, _, than): &(usize, usize, usize, Claim)| {
                    claim.0 < than.0 || (claim.0 == than.0 && claim.1 < than.1)
                };
                if least.as_ref().is_none_or(less) {
                    least = Some((e, p, v, claim));
                }
            }
        }
        if let Some((e, p, v, _)) = least {
            let engine = &mut self.engines[e];
            engine.strip.fill(frame);
            engine.parts[p]
                .part
                .take(v, frame, &engine.strip, &self.pace);
        }
    }

    /// Starts the notes that are under way at a tick of a row, with what is left of them: of
    /// the track, or of one of its slots.
    fn cover(
        &mut self,
        t: usize,
        only: Option<u8>,
        tick: i64,
        frame: usize,
        row: &RowSpan,
        rows: &Rows,
        block: &mut Block,
    ) {
        #[derive(Clone, Copy)]
        struct Under {
            order: usize,
            slot: u8,
            note: u16,
            at: i64,
        }
        let program = block.sequencer.program();
        let looped = match block.sequencer.loop_region() {
            Loop::Pattern(order) => order == row.order as usize,
            Loop::Range { order, .. } => order == row.order as usize,
            _ => false,
        };
        let now = row.clock as i64 + tick;
        // (A looped pattern has nothing before it.)
        let alone = looped || row.wrap;
        // The clips a note may be in, the latest first: the pattern's place in the order list,
        // where it starts on the clock, how much of it is over, and the clip.
        let clips = |f: &mut dyn FnMut(usize, i64, i64, &ClipPlay) -> bool| {
            let mut start = row.clock as i64 - row.row as i64 * ROW;
            for back in 0..if alone { 1 } else { BACK_ORDERS } {
                let Some(order) = (row.order as usize).checked_sub(back) else {
                    break;
                };
                let Some(pattern) = program.pattern_at(order) else {
                    break;
                };
                let rows = program.pattern_rows(pattern).unwrap_or(0) as i64;
                if back > 0 {
                    start -= rows * ROW;
                }
                if now - start - rows * ROW > BACK_TICKS {
                    break;
                }
                let clip = self.play.track(pattern, t).and_then(|p| p.clip.as_ref());
                let Some(clip) = clip.filter(|c| only.is_none_or(|only| only == c.slot)) else {
                    continue;
                };
                let engine = self.engine_at(t, clip.slot);
                let holds = engine.is_some_and(|e| self.engines[e].holds_notes());
                if holds && !f(order, start, (now - start).min(rows * ROW), clip) {
                    break;
                }
            }
        };
        // No note that started before this is under way.
        let mut oldest = now;
        clips(&mut |_, start, over, clip| {
            let reach = now - clip.longest as i64;
            if start + over > reach {
                oldest = oldest.min(reach.max(start));
            }
            true
        });
        let mut under = [None::<Under>; 128];
        let mut count = 0;
        // The keys of each slot that a later note struck again: that ended those before it.
        let mut struck = [(0u8, 0u128); BACK_SLOTS];
        // And the strings that were played again.
        let mut strings = 0u16;
        let mut looked = 0;
        clips(&mut |order, start, over, clip| {
            if start + over <= oldest {
                return false;
            }
            let of_slot = |(slot, _): &(u8, u128)| *slot == clip.slot || *slot == 0;
            let keys = struck.iter().position(of_slot).unwrap_or(BACK_SLOTS - 1);
            struck[keys].0 = clip.slot;
            let before = clip.heads.partition_point(|n| (n.tick as i64) < over);
            for (n, note) in clip.heads[..before].iter().enumerate().rev() {
                looked += 1;
                let at = start + note.tick as i64;
                if at < oldest || looked > BACK_NOTES {
                    return false;
                }
                let key = 1u128 << (note.pitch & 127);
                let mut end = at + note.len as i64;
                if note.mute {
                    continue;
                }
                let (mut string, mut waits) = (0, false);
                if note.says {
                    let play = &clip.notes[n].play;
                    string = (1u16 << (play.string & 15)) & !1;
                    waits = at + play.late as i64 > now;
                    end = at + self.way(t, order, n, block.sequencer).end as i64;
                }
                if string != 0 {
                    if strings & string != 0 {
                        continue;
                    }
                    // (One that is yet to be struck stops nothing.)
                    strings |= if waits { 0 } else { string };
                } else {
                    if struck[keys].1 & key != 0 {
                        continue;
                    }
                    struck[keys].1 |= if waits { 0 } else { key };
                }
                if end > now && count < under.len() {
                    under[count] = Some(Under {
                        order,
                        slot: clip.slot,
                        note: n as u16,
                        at,
                    });
                    count += 1;
                }
            }
            true
        });
        // The oldest first, as they were struck.
        under[..count].reverse();
        // More than an engine has voices for would only take them from each other: the newest.
        let mut newer = [0u8; 256];
        for place in under[..count].iter_mut().rev() {
            let Some(slot) = place.map(|u| u.slot) else {
                continue;
            };
            let engine = self.engine_at(t, slot).map(|e| &self.engines[e]);
            let most = engine.map_or(0, |e| if e.is_mono() { 128 } else { e.voices() });
            let newer = &mut newer[slot as usize];
            if *newer as usize >= most {
                *place = None;
            }
            *newer = newer.saturating_add(1);
        }
        for i in 0..count {
            let Some(u) = under[i] else {
                continue;
            };
            let pattern = program.pattern_at(u.order).unwrap_or(0);
            let clip = self.play.track(pattern, t).and_then(|p| p.clip.as_ref());
            let Some(clip) = clip else {
                continue;
            };
            let (slot, touch, note) = (clip.slot, clip.touch, clip.notes[u.note as usize]);
            let says = clip.says(u.note as usize);
            let key = self.play.patterns[pattern].key;
            let there = |s: &Sounding| {
                (s.track as usize, s.slot, s.pitch, s.at) == (t, slot, note.pitch, u.at)
                    && s.string == note.play.string
            };
            if self.sounding.iter().any(there) {
                continue;
            }
            let mono = self
                .engine_at(t, slot)
                .is_some_and(|e| self.engines[e].is_mono());
            let above = &under[i + 1..count];
            let mono = mono && note.play.string == 0;
            if mono && above.iter().flatten().any(|u| u.slot == slot) {
                // Another is on top of it: it only waits.
                self.remember(Sounding {
                    order: 0,
                    by: By::Clip,
                    track: t as u8,
                    slot,
                    pitch: note.pitch,
                    velocity: note.vel,
                    touch,
                    id: note.id,
                    pattern: key,
                    tick: note.tick,
                    at: u.at,
                    end: u.at + note.len as i64,
                    on: false,
                    up: false,
                    string: 0,
                    moving: 0,
                });
                continue;
            }
            if says {
                let cue = Cue {
                    by: By::Clip,
                    note,
                    way: self.way(t, u.order, u.note as usize, block.sequencer),
                    slot,
                    touch,
                    pattern: key,
                    place: u.at,
                };
                self.go_on(t, cue, now, frame, rows, block);
                continue;
            }
            let voice = (slot, touch);
            let order = self.play_note(t, voice, &note, key, u.at, frame, false, block.strips);
            if let Some(order) = order {
                self.look_ahead(t, order, (u.order, u.note as usize), frame, rows, block);
            }
        }
    }

    /// Engines that were put in while notes were under way start them.
    fn fresh_engines(&mut self, t: usize, rows: &Rows, block: &mut Block) {
        for i in 0..self.of_track[t].len() {
            let e = self.of_track[t][i] as usize;
            if !std::mem::take(&mut self.engines[e].fresh) {
                continue;
            }
            let slot = self.engines[e].slot;
            // (A row the song goes to with this block looks for them by itself.)
            let sought = |p: &&Part| p.starts && (p.row.wrap || self.seek);
            if let Some(part) = rows.at(0).filter(|p| !sought(p)) {
                let tick = if part.row.held {
                    0
                } else {
                    first_tick(&part.row, block.head, self.rate)
                };
                self.cover(t, Some(slot), tick, 0, &part.row, rows, block);
            }
        }
    }

    /// Holds the notes that sound against the clips they are of, which were replaced.
    fn hold_against_clip(&mut self, t: usize, rows: &Rows, block: &Block) {
        let now = rows.at(0).map(|p| {
            let tick = if p.row.held {
                0.0
            } else {
                p.row.tick_at(block.head, self.rate)
            };
            p.row.clock as f64 + tick
        });
        for i in (0..self.sounding.len()).rev() {
            let Some(s) = self.sounding.get(i).copied() else {
                continue;
            };
            if s.track as usize != t || s.by != By::Clip {
                continue;
            }
            let pattern = self.play.pattern_of(s.pattern);
            let clip = pattern.and_then(|p| self.play.patterns[p].tracks[t].clip.as_ref());
            let clip = clip.filter(|clip| clip.slot == s.slot);
            let note = clip.and_then(|clip| {
                let n = clip.place(s.id)?;
                Some((clip.notes[n], self.ring(pattern?, clip, n)))
            });
            let at = |n: &Note| s.at - s.tick as i64 + n.tick as i64;
            let sounds = |(n, way): &(Note, Way)| {
                let end = (at(n) + way.end as i64) as f64;
                let from = (at(n) + n.play.late as i64) as f64;
                !n.mute && now.is_none_or(|now| from <= now && now < end)
            };
            let Some((note, way)) = note.filter(sounds) else {
                self.end(i, 0);
                continue;
            };
            let place = &mut self.sounding[i];
            place.at = at(&note);
            place.end = place.at + way.end as i64;
            place.tick = note.tick;
            let fingered = s.moving != 0 || !note.play.is_plain();
            if fingered || s.string != 0 {
                self.refinger(i, &note, &way);
            }
            if (note.pitch, note.vel) == (s.pitch, s.velocity) {
                if fingered {
                    self.guide(i, rows, block.head);
                }
                continue;
            }
            let Some(e) = self.engine_at(t, s.slot) else {
                continue;
            };
            let engine = &mut self.engines[e];
            let strike = engine.strike(note.pitch, note.vel, s.touch);
            let Some(mut strike) = strike.filter(|_| s.pitch == note.pitch || !engine.is_kit())
            else {
                self.end(i, 0);
                continue;
            };
            if s.on {
                let part = &mut engine.parts[strike.part].part;
                if note.pitch != s.pitch {
                    strike.start.string = self.sounding[i].string;
                    strike.start.glide_frames = self.pace.frames(RETUNE_SECONDS).max(2.0);
                    let (start, strip) = (&strike.start, &engine.strip);
                    part.slide_note(s.order, start, None, 0, strip, &self.pace);
                    if engine.last_key == Some(s.pitch) {
                        engine.last_key = Some(note.pitch);
                    }
                }
                let level = strike.start.level;
                part.set_note_level(s.order, level, 0, &engine.strip, &self.pace);
            }
            let place = &mut self.sounding[i];
            (place.pitch, place.velocity) = (note.pitch, note.vel);
            if fingered {
                self.guide(i, rows, block.head);
            }
        }
    }

    /// What rings on of the track ends, its held notes play on (see [`LiveControl::Hush`]).
    ///
    /// [`LiveControl::Hush`]: super::LiveControl::Hush
    fn hush_track(&mut self, t: usize) {
        for &e in &self.of_track[t] {
            let engine = &mut self.engines[e as usize];
            engine.strip.stay_silent();
            let held = |order: u64| self.sounding.iter().any(|s| s.on && s.order == order);
            for sound in &mut engine.parts {
                let (strip, pace) = (&engine.strip, &self.pace);
                sound.part.silence_but(held, 0, strip, pace);
            }
        }
    }

    fn keys_of(&mut self, t: usize, rows: &Rows, block: &mut Block) {
        for k in 0..self.keys.len() {
            let (track, event) = self.keys[k];
            if track as usize != t {
                continue;
            }
            match event {
                KeyEvent::On {
                    slot,
                    pitch,
                    velocity,
                    touch,
                } => {
                    let hit = Hit {
                        track: t,
                        slot,
                        pitch,
                        velocity,
                        touch,
                        frame: 0,
                        live: true,
                        slides: true,
                        manner: Manner::PLAIN,
                    };
                    let joined = self.blow_key(&hit, block.strips);
                    let Some(order) = joined.or_else(|| self.strike(&hit, block.strips)) else {
                        continue;
                    };
                    self.remember(Sounding {
                        order,
                        by: By::Key,
                        track,
                        slot,
                        pitch,
                        velocity,
                        touch,
                        id: 0,
                        pattern: 0,
                        tick: 0,
                        at: 0,
                        end: i64::MAX,
                        on: true,
                        up: false,
                        string: 0,
                        moving: 0,
                    });
                }
                KeyEvent::Pluck { slot, touch, note } => {
                    self.finger_key(t, slot, touch, &note, rows, block);
                }
                KeyEvent::Off { pitch } => {
                    let pedal = self.hands[t].pedal;
                    if pitch > 127 {
                        self.lift_all(t);
                    }
                    let ours = |s: &Sounding| {
                        s.by == By::Key
                            && !s.up
                            && s.track == track
                            && (pitch > 127 || s.pitch == pitch)
                    };
                    for i in (0..self.sounding.len()).rev() {
                        if !self.sounding.get(i).is_some_and(ours) {
                            continue;
                        }
                        if !pedal {
                            if pitch > 127 || !self.lift_key(i, block.strips) {
                                self.end(i, 0);
                            }
                            continue;
                        }
                        self.sounding[i].up = true;
                        let s = self.sounding[i];
                        if let Some(e) = self.engine_at(t, s.slot) {
                            for sound in &mut self.engines[e].parts {
                                sound.part.pedal_note(s.order);
                            }
                        }
                    }
                }
                KeyEvent::Pedal(down) => {
                    self.hands[t].pedal = down;
                    for i in (0..self.sounding.len()).rev() {
                        let up = |s: &Sounding| s.by == By::Key && s.up && s.track == track;
                        let ends = !down && self.sounding.get(i).is_some_and(up);
                        if ends && !self.lift_key(i, block.strips) {
                            self.end(i, 0);
                        }
                    }
                }
            }
        }
    }

    /// The cells of the track on drum kits.
    fn cells_of(&mut self, t: usize, at: &mut usize, rows: &Rows, block: &mut Block) {
        for c in 0..self.cells.len() {
            let event = self.cells[c];
            let frame = event.frame.saturating_sub(block.head);
            if event.track as usize != t || frame >= BLOCK as u64 {
                continue;
            }
            let frame = frame as usize;
            self.steer_to(t, frame, at, rows, block);
            let Some(e) = self.engine_at(t, event.slot) else {
                continue;
            };
            let mut level = None;
            match event.what {
                KitCell::Strike { pitch, velocity } => {
                    if let Some(old) = self.cell_notes[t].take() {
                        self.release_voice(t, old.slot, old.order, frame);
                    }
                    let hit = Hit {
                        track: t,
                        slot: event.slot,
                        pitch,
                        velocity,
                        touch: 1.0,
                        frame,
                        live: false,
                        slides: false,
                        manner: Manner::PLAIN,
                    };
                    let before = self.order;
                    self.strike(&hit, block.strips);
                    if self.order != before {
                        self.cell_notes[t] = Some(CellNote {
                            order: self.order,
                            slot: event.slot,
                            pitch,
                            velocity,
                            level: 1.0,
                        });
                    }
                }
                KitCell::Level(to) => {
                    level = self.cell_notes[t].as_mut().map(|note| {
                        note.level = to;
                        *note
                    });
                }
                KitCell::Velocity(velocity) => {
                    level = self.cell_notes[t].as_mut().map(|note| {
                        note.velocity = velocity;
                        *note
                    });
                }
                KitCell::Off => {
                    if let Some(note) = self.cell_notes[t].take() {
                        self.release_voice(t, note.slot, note.order, frame);
                    }
                }
            }
            let engine = &mut self.engines[e];
            let Some(note) = level.filter(|note| note.slot == event.slot) else {
                continue;
            };
            if let Some(strike) = engine.strike(note.pitch, note.velocity, 1.0) {
                let part = &mut engine.parts[strike.part].part;
                let level = strike.start.level * note.level;
                engine.strip.fill(frame);
                part.set_note_level(note.order, level, frame, &engine.strip, &self.pace);
            }
        }
    }

    /// Moves the parameters that lanes have, where the block ends.
    fn params(&mut self, rows: &Rows, block: &mut Block) {
        if let Some(part) = rows.at(BLOCK - 1) {
            let last = block.head + BLOCK as u64 - 1;
            let tick = part.row.row as f64 * ROW as f64 + part.row.tick_at(last, self.rate) + NUDGE;
            for t in 0..MAX_TRACKS {
                let Some(lanes) = self.lanes(part, t).cloned() else {
                    continue;
                };
                for lane in lanes.list.iter() {
                    let LaneTarget::Param(param) = &lane.target else {
                        continue;
                    };
                    let at = lane.at(tick);
                    if let Some(e) = self.engine_at(t, param.slot) {
                        self.engines[e].rule(param, at);
                    }
                    block.bank.rule_param(t, param, at);
                }
            }
        }
        for engine in &mut self.engines {
            engine.run_params();
        }
        block.bank.run_params();
    }

    /// Says where the song's beat is in the block that is rendered next.
    pub(super) fn set_beat(&mut self, beat: Beat) {
        self.pace.beat = beat;
    }

    /// Renders the block, each engine through its track's strip, over what is there; those of a
    /// track that has a chain into that. The strips are written. `live`: the computer's input.
    pub(super) fn render(
        &mut self,
        head: u64,
        live: Option<Sides>,
        strips: &mut TrackStrips,
        bank: &mut VoiceBank,
        chains: &mut Chains,
        left: &mut [f32; BLOCK],
        right: &mut [f32; BLOCK],
    ) {
        let step = 1.0 / (LEAVE_SECONDS * self.pace.rate);
        let leaving = self.leaving.iter_mut();
        let leaving = leaving.filter(|(_, left)| *left > 0.0);
        let leaving = leaving.map(|(engine, left)| (engine, Some(left)));
        let engines = self.engines.iter_mut().map(|e| (e, None));
        for (engine, fading) in engines.chain(leaving) {
            let track = engine.track as usize;
            if engine.is_awake() {
                engine.strip.pedal = self.hands[track].pedal as u8 as f32;
                engine.strip.fill(BLOCK);
                if engine.listens {
                    carrier::hear(&self.tape, &self.sounding, engine, fading.is_some(), live);
                }
            }
            let start = fading.as_deref().copied().unwrap_or(1.0);
            for sound in &mut engine.parts {
                let part = &mut sound.part;
                if !part.render(&engine.strip, &self.pace) {
                    continue;
                }
                if fading.is_some() {
                    for i in 0..BLOCK {
                        let level = (start - step * (i + 1) as f32).max(0.0);
                        part.left[i] *= level;
                        part.right[i] *= level;
                    }
                }
                let sends = (part.reverb, part.chorus);
                let bare = peak(&part.left, &part.right);
                bank.add_bare_peak(track, bare);
                if chains.collect(track, sends, &part.left, &part.right, bare) {
                    continue;
                }
                strips.place(track, sends, &mut part.left, &mut part.right);
                for i in 0..BLOCK {
                    left[i] += part.left[i];
                    right[i] += part.right[i];
                }
                let level = peak(&part.left, &part.right);
                bank.add_to_track(track, &part.left, &part.right, level);
            }
            if let Some(left) = fading {
                *left = (start - step * BLOCK as f32).max(0.0);
            }
            engine.next_block(head);
        }
        self.tape.next_block();
    }
}
