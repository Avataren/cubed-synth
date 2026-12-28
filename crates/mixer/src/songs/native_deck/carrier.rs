//! The voice of a patch through which the recordings of a track are heard, and the computer's
//! input: held open while there is something for it to hear.
//!
//! It is a note like others in the deck's list ([`By::Tape`]), at 440 Hz and full velocity. The
//! patch has one voice, so notes and keys on the same instrument take that over without a new
//! attack: they give it their pitch and velocity (a vocoder is played so) and never close it, and
//! where the last of them ends it stays.

use super::*;
use crate::songs::native_audio::AudioPlay;
use crate::songs::native_live::MonitorMode;
use crate::songs::native_tape::Cue;

/// The key it is held open with, 440 Hz.
const PITCH: u8 = 69;

impl Deck {
    /// Takes the recordings of an edited song; the old ones come back.
    pub(in crate::songs) fn swap_audio(
        &mut self,
        play: Option<Arc<AudioPlay>>,
        head: u64,
    ) -> Option<Arc<AudioPlay>> {
        self.tape.swap(play, head)
    }

    /// The song has other patterns: no clip starts until those for them have come.
    pub(in crate::songs) fn wait_for_audio(&mut self) {
        self.tape.set_stale();
    }

    pub(in crate::songs) fn set_monitor(&mut self, track: usize, mode: MonitorMode) {
        self.tape.set_monitor(track, mode);
    }

    /// Whether a track monitors the computer's input.
    pub(in crate::songs) fn listens(&self) -> bool {
        self.tape.listens()
    }

    /// Mixes what the patches hear in the block.
    pub(super) fn run_tape(&mut self, rows: &Rows, block: &Block) {
        let cue = Cue {
            rows,
            spans: block.spans,
            head: block.head,
            end: block.end,
            let_go: self.let_go,
            seek: self.seek,
        };
        for t in 0..MAX_TRACKS {
            let engine = self.tape.slot(t).and_then(|slot| self.engine_at(t, slot));
            let heard = engine.is_some_and(|e| {
                let engine = &self.engines[e];
                engine.listens && !engine.strip.audible.rests_at(0.0)
            });
            self.tape.run(t, &cue, heard);
        }
        // Each engine is given what its track has, unless another is for it.
        let turn = BLOCK as f32 / (LEAVE_SECONDS * self.pace.rate);
        for engine in self.engines.iter_mut().filter(|e| e.listens) {
            let t = engine.track as usize;
            let to = (self.tape.slot(t) == Some(engine.slot)) as u8 as f32;
            let now = engine.given[1];
            engine.given = match self.tape.sounds(t) {
                true => [now, now + (to - now).clamp(-turn, turn)],
                false => [to; 2],
            };
        }
    }

    /// What an engine that is put in begins with: nothing of a sound that is under way.
    pub(super) fn give_to(&self, engine: &mut TrackEngine) {
        let sounds = self.tape.sounds(engine.track as usize);
        engine.given = [!sounds as u8 as f32; 2];
    }

    /// Whether the voice of an instrument on a track is held open for what it hears.
    pub(super) fn is_carried(&self, t: usize, slot: u8) -> bool {
        self.carrier(t, slot).is_some()
    }

    fn carrier(&self, t: usize, slot: u8) -> Option<usize> {
        let ours = |s: &Sounding| s.by == By::Tape && (s.track as usize, s.slot) == (t, slot);
        self.sounding.iter().position(ours)
    }

    /// Opens the voice of a track that has something to hear in the block, or soon, and lets go
    /// of it when there is nothing any more.
    pub(super) fn carry(&mut self, t: usize, strips: &mut TrackStrips) {
        let slot = self.tape.slot(t);
        let wanted = slot.filter(|_| self.tape.wants(t));
        for i in (0..self.sounding.len()).rev() {
            let s = self.sounding[i];
            if s.by != By::Tape || s.track as usize != t {
                continue;
            }
            let engine = self.engine_at(t, s.slot).map(|e| &self.engines[e]);
            // (It may have been taken from it.)
            let there = engine.is_some_and(|e| !s.on || e.parts[0].part.holds(s.order));
            // One that another instrument has taken the place of still fades out.
            let fades = slot != Some(s.slot) && engine.is_some_and(|e| e.given != [0.0; 2]);
            if !there || !(wanted == Some(s.slot) || fades) {
                self.end(i, 0);
            }
        }
        let Some(slot) = wanted.filter(|slot| !self.is_carried(t, *slot)) else {
            return;
        };
        let Some(e) = self.engine_at(t, slot).filter(|e| self.engines[*e].listens) else {
            return;
        };
        let engine = &mut self.engines[e];
        let Some(strike) = engine.strike(PITCH, 127, 1.0) else {
            return;
        };
        let part = &mut engine.parts[strike.part].part;
        // A note or a key that is held already carries it, at the level it should have.
        let held = self
            .sounding
            .iter()
            .find(|s| s.on && (s.track as usize, s.slot) == (t, slot) && part.holds(s.order));
        let held = held.map(|s| s.order);
        let order = match held {
            Some(order) => {
                part.set_note_level(order, strike.start.level, 0, &engine.strip, &self.pace);
                order
            }
            None => {
                let start = NoteStart {
                    note: PITCH as f32,
                    ..strike.start
                };
                strips.wake(t);
                self.begin(e, strike.part, start, 0)
            }
        };
        self.remember(Sounding {
            order,
            by: By::Tape,
            track: t as u8,
            slot,
            pitch: PITCH,
            velocity: 127,
            touch: 1.0,
            id: 0,
            pattern: 0,
            tick: 0,
            at: 0,
            end: i64::MAX,
            on: held.is_none(),
            up: false,
            string: 0,
            moving: 0,
        });
    }

    /// Gives the voice of a note that ends back to what is heard through it, at the pitch it has;
    /// false if there is nothing.
    pub(super) fn hand_back(&mut self, i: usize) -> bool {
        let s = self.sounding[i];
        let Some(back) = self.carrier(s.track as usize, s.slot) else {
            return false;
        };
        let holds = self.engine_at(s.track as usize, s.slot).is_some_and(|e| {
            let mut parts = self.engines[e].parts.iter();
            parts.any(|p| p.part.holds(s.order))
        });
        if holds && s.by != By::Tape {
            self.sounding[back].order = s.order;
            self.sounding[back].on = true;
        }
        holds && s.by != By::Tape
    }
}

/// Hands an engine what its patch hears in the block. `leaves`: another has taken its place. Its
/// strip is written.
pub(super) fn hear(
    tape: &Tape,
    sounding: &[Sounding],
    engine: &mut TrackEngine,
    leaves: bool,
    live: Option<Sides>,
) {
    let t = engine.track as usize;
    let on = |s: &&Sounding| s.on && (s.track, s.slot) == (engine.track, engine.slot);
    // What goes through the voice is heard on a muted track if the input or a key does: then only
    // the recordings are mute.
    let open = tape.is_monitored(t);
    let by_hand = match sounding.iter().find(on).filter(|_| !leaves) {
        Some(note) => Some(open || note.by == By::Key),
        None => open.then_some(true),
    };
    let part = &mut engine.parts[0].part;
    if let Some(by_hand) = by_hand {
        part.set_live(by_hand);
    }
    let audible = (by_hand == Some(true)).then_some(&engine.strip.audible.at);
    let (mut left, mut right) = ([0.0; BLOCK], [0.0; BLOCK]);
    if tape.feed(t, live, audible, engine.given, [&mut left, &mut right]) {
        part.hear(&left, &right);
    }
}
