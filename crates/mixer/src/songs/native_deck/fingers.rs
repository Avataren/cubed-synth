//! Notes that say how they are played ([`Play`]): on a string, hammered and slid, bent and
//! shaken, struck late or many times.
//!
//! * **A string** has one note: the next one on it stops it, and what is on the others is left
//!   alone, whatever the patch says of its voices. A note that is hammered or slid goes on with
//!   the voice of the one before, without a stroke. (Notes that name no string go on with the
//!   last that named none.)
//! * **The finger** takes a note's pitch along ([`Moving`]): a slide, a bend, a vibrato. Where it
//!   is is worked out from the song's clock, block by block, so that it is right after a seek and
//!   when the tempo changes, and a slide arrives on the tick of the note it goes to.
//! * **What the hands do besides** is told to the patch as a [`Touch`]. One without a string to
//!   touch plays the plain version: a palm or a finger on the string is a shorter, softer note.
//!
//! A song without such notes has nothing of this, and nothing here is done for it.

use std::f32::consts::TAU;

use cubed_dsp::touch::{Blow, Damped, Node, Reached};
use cubed_dsp::Touch;
use cubed_tracker::native::tab::{
    Damp, Harmonic, Reach, Shake, SlideIn, SlideOut, Strike as Struck, Stroke,
};

use super::*;
use crate::midi::voice::{Course, PLACE, PLACES};
use crate::songs::native_play::ways::{far, goes_on, slides_there, Way, GAP};

/// Notes whose pitch or level moves, or that are struck again, at a time.
pub(super) const MOVING: usize = 128;
/// Notes that are struck later than their place.
pub(super) const WAITING: usize = 128;
/// A slide takes so long, by the frets it passes.
const SLIDE_SECONDS: (f32, f32) = (0.03, 0.12);
const FRET_SECONDS: f32 = 0.014;
/// The way of a slide from nowhere and to nowhere, in semitones, and the time.
const IN: (f32, f32) = (4.0, 0.11);
const OUT: (f32, f32) = (5.0, 0.16);
/// A vibrato: turns a second, when it comes and how long it takes to.
const SHAKES: f32 = 5.5;
const SHAKE_AFTER: f32 = 0.15;
const SHAKE_RISE: f32 = 0.35;
/// How far, in semitones: slight and wide.
const SLIGHT: f32 = 0.27;
const WIDE: f32 = 0.74;
/// What an upstroke has of a downstroke's force.
pub(in crate::songs) const UP: f32 = 0.92;
/// What is left of the force of a note that is hammered or slid to from nowhere.
const FROM_NOWHERE: f32 = 0.55;
/// Of a patch without strings: how loud and how hard a note under the palm is and how fast it
/// dies, and a dead one.
const PALM: Muffled = Muffled {
    level: 0.75,
    force: 0.6,
    seconds: 0.13,
};
const DEAD: Muffled = Muffled {
    level: 0.5,
    force: 0.35,
    seconds: 0.016,
};

struct Muffled {
    level: f32,
    force: f32,
    seconds: f32,
}

/// What a [`Hit`] is besides a key that is struck.
#[derive(Clone, Copy, Debug)]
pub(super) struct Manner {
    /// 0: none is named.
    pub string: u8,
    pub touch: Touch,
    /// Semitones from its pitch at the start.
    pub away: f32,
    /// How loud, and how hard as the patch is told, of what the velocity says.
    pub level: f32,
    pub force: f32,
}

impl Manner {
    pub const PLAIN: Manner = Manner {
        string: 0,
        touch: Touch::NONE,
        away: 0.0,
        level: 1.0,
        force: 1.0,
    };
}

/// A note that is about to start.
#[derive(Clone, Copy, Debug)]
pub(super) struct Cue {
    pub by: By,
    pub note: Note,
    pub way: Way,
    pub slot: u8,
    pub touch: f32,
    /// The key of the note's pattern.
    pub pattern: u64,
    /// The place of the note on the clips' clock. (It starts `late` ticks after it.)
    pub place: i64,
}

impl Cue {
    fn starts(&self) -> i64 {
        self.place + self.note.play.late as i64
    }
}

/// A note of a clip that is struck later than its place.
#[derive(Clone, Copy, Debug)]
pub(super) struct Waiting {
    track: u8,
    cue: Cue,
}

/// A note that the finger moves, or that is struck again and again.
#[derive(Clone, Copy, Debug)]
pub(in crate::songs) struct Moving {
    /// The number the deck's note has it by.
    id: u32,
    play: Play,
    /// Where it started and ends, on the clips' clock; of a key by hand, on its own.
    at: i64,
    end: i64,
    /// The ticks its bend is spread over.
    long: f32,
    /// The semitones its finger goes in the end, for the note after it.
    on: f32,
    /// The semitones from its pitch where the finger comes from, and in what time.
    from: (f32, f32),
    /// How fast it dies away by itself, in seconds; 0: as its patch has it.
    fades: f32,
    /// Seconds since its start at the first frame of the block.
    age: f32,
    /// The tick of its next stroke, and how many there have been.
    next: i64,
    strokes: u32,
    /// No two notes are shaken alike.
    hand: f32,
}

/// What is to be done next on a track, in time.
pub(super) enum Due {
    /// A note ends.
    End(usize),
    /// A note that waited is struck.
    Late(usize),
    /// A note is struck again.
    Again(usize),
}

/// Slowly off, slowly there: a smooth way from 0 to 1.
fn ease(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

/// How long a finger takes for so many semitones.
fn slide_seconds(semitones: f32) -> f32 {
    let (least, most) = SLIDE_SECONDS;
    (least + FRET_SECONDS * (semitones.abs() - 1.0)).clamp(least, most)
}

impl Moving {
    /// The finger on a note that starts and ends at these ticks.
    pub(in crate::songs) fn of(
        note: &Note,
        way: &Way,
        at: i64,
        end: i64,
        tick_seconds: f32,
    ) -> Moving {
        let whole = (end - at) as f32 * tick_seconds;
        let far = match note.play.slide_in {
            SlideIn::None => 0.0,
            SlideIn::Above => IN.0,
            _ => -IN.0,
        };
        Moving {
            id: 0,
            play: note.play,
            at,
            end,
            long: way.long as f32,
            on: way.on as f32,
            from: (far, IN.1.min(0.4 * whole).max(0.01)),
            fades: 0.0,
            age: 0.0,
            next: i64::MAX,
            strokes: 0,
            hand: (note.id.wrapping_mul(29) ^ (note.pitch as u32 * 7) ^ note.tick as u32) as f32
                * 0.137
                % 1.0,
        }
    }

    /// Where the finger is: semitones from the note's pitch, and how loud the note is. `age`:
    /// seconds since the note started, `clock`: the tick.
    pub(in crate::songs) fn at(&self, age: f32, clock: f64, tick_seconds: f32) -> (f32, f32) {
        let age = age.max(0.0);
        let whole = (self.end - self.at) as f32 * tick_seconds;
        let (mut pitch, mut level) = (0.0, 1.0);
        if !self.play.bend.is_none() {
            let since = (clock - self.at as f64) as f32;
            pitch += self.play.bend.at(since / self.long.max(1.0));
        }
        if self.play.vibrato != Shake::None {
            pitch += self.shaken(age, whole, pitch);
        }
        if self.from.0 != 0.0 {
            pitch += self.from.0 * (1.0 - ease(age / self.from.1));
        }
        let left = (self.end as f64 - clock) as f32 * tick_seconds;
        if self.on != 0.0 {
            let seconds = slide_seconds(self.on).min(0.5 * whole);
            pitch += (self.on - pitch) * ease(1.0 - left / seconds.max(1e-4));
        }
        if self.play.slide_out != SlideOut::None {
            let (far, seconds) = OUT;
            let way = 1.0 - left / seconds.min(0.5 * whole).max(1e-4);
            let way = way.clamp(0.0, 1.0);
            let far = match self.play.slide_out {
                SlideOut::Up => far,
                _ => -far,
            };
            // (Faster and faster, and lifted off as it goes.)
            pitch += far * way * way;
            level *= (1.0 - way) * (1.0 + way);
        }
        if self.fades > 0.0 {
            level *= (-age / self.fades).exp();
        }
        (pitch, level)
    }

    /// The vibrato: up from the note and back, as a finger pushes a string over a fret; around
    /// the pitch of one that is bent already. It comes in when the note has been there for a
    /// while and grows, and no hand is a clock.
    fn shaken(&self, age: f32, whole: f32, bent: f32) -> f32 {
        let t = age - SHAKE_AFTER.min(0.2 * whole);
        if t <= 0.0 {
            return 0.0;
        }
        let deep = match self.play.vibrato {
            Shake::Wide => WIDE,
            _ => SLIGHT,
        };
        let grown = ease(t / SHAKE_RISE.min(0.4 * whole).max(0.05));
        let grown = grown * (0.85 + 0.15 * (t / 1.5).min(1.0));
        let turn = |hz: f32, k: f32| (TAU * (hz * t + k * self.hand)).sin();
        let start = |k: f32| (TAU * k * self.hand).sin();
        let turns = SHAKES * t + 0.05 * (turn(0.83, 1.0) - start(1.0));
        let turns = turns + 0.03 * (turn(1.9, 2.0) - start(2.0));
        let uneven = 1.0 + 0.08 * turn(1.27, 3.0);
        let above = 0.5 * (1.0 - (2.0 * bent.abs()).min(1.0));
        deep * grown * uneven * (above - 0.5 * (TAU * turns.fract()).cos())
    }

    /// Whether the finger does anything with it, or it is struck once and left alone.
    pub(in crate::songs) fn moves(&self) -> bool {
        let play = &self.play;
        !play.bend.is_none()
            || play.vibrato != Shake::None
            || play.slide_out != SlideOut::None
            || self.on != 0.0
            || self.from.0 != 0.0
            || self.fades > 0.0
            || self.next != i64::MAX
    }

    /// The ticks between two strokes of a tremolo, or between two notes of a trill.
    fn between(&self) -> Option<i64> {
        let play = &self.play;
        let ticks = match (play.trill, play.tremolo) {
            (0, 0) => return None,
            (0, ticks) => ticks,
            _ => play.trill_ticks,
        };
        (ticks > 0).then_some(ticks.max(20) as i64)
    }

    /// Sets the next stroke after `strokes` of them. (None comes so late that it would be cut off
    /// as it begins.)
    fn strike_after(&mut self, strokes: u32) {
        self.strokes = strokes;
        self.next = i64::MAX;
        if let Some(ticks) = self.between() {
            let next = self.at + ticks * (strokes as i64 + 1);
            if next + ticks / 2 < self.end {
                self.next = next;
            }
        }
    }
}

/// What the hands do to a note, as a patch with strings is told.
fn touch_of(play: &Play, reached: Reached) -> Touch {
    let partial = match play.harmonic {
        Harmonic::None => 0,
        _ => play.partial,
    };
    Touch {
        reached,
        damped: match play.damp {
            Damp::Open => Damped::Open,
            Damp::Palm => Damped::Palm,
            Damp::Dead => Damped::Dead,
        },
        blow: match play.strike {
            Struck::Pluck => Blow::Own,
            Struck::Tap => Blow::Tap,
            Struck::Slap => Blow::Slap,
            Struck::Pop => Blow::Pop,
        },
        partial,
        node: match play.harmonic {
            Harmonic::Pinch => Node::Pinched,
            Harmonic::Tapped => Node::Tapped,
            _ => Node::Light,
        },
        fingered: true,
        force: 0,
        louder: 0.0,
        turn: 0,
    }
}

/// How hard a finger comes down: as the patch would be told of a stroke.
fn force_of(start: &NoteStart) -> u8 {
    (127.0 * start.velocity).round().clamp(1.0, 127.0) as u8
}

impl Deck {
    /// The seconds of a tick, and the clock at a frame of the block; `None` where the song has no
    /// row.
    pub(super) fn clock_at(&self, frame: usize, rows: &Rows, head: u64) -> Option<(f32, f64)> {
        let row = rows.at(frame.min(BLOCK - 1))?.row;
        let clock = row.clock as f64 + row.tick_at(head + frame as u64, self.rate);
        Some(((row.sec_per_row / ROW as f64) as f32, clock))
    }

    /// The seconds of a tick where no row plays, or of a key by hand.
    fn tick_seconds(&self) -> f32 {
        (60.0 / self.pace.beat.bpm(0) / (4 * ROW) as f64) as f32
    }

    fn moving(&self, i: usize) -> Option<usize> {
        let id = self.sounding[i].moving;
        (id != 0).then_some(())?;
        self.moving.iter().position(|m| m.id == id)
    }

    /// Takes a note off the deck's list.
    pub(super) fn forget(&mut self, i: usize) {
        if let Some(m) = self.moving(i) {
            self.moving.swap_remove(m);
        }
        self.sounding.remove(i);
    }

    /// Where the finger has a note at a frame of the block: semitones, and how loud.
    fn finger(&self, m: &Moving, live: bool, frame: usize, rows: &Rows, head: u64) -> (f32, f32) {
        let age = m.age + frame as f32 / self.rate as f32;
        let (seconds, clock) = match live {
            false => self
                .clock_at(frame, rows, head)
                .unwrap_or((self.tick_seconds(), m.at as f64)),
            true => {
                let seconds = self.tick_seconds();
                (seconds, (age / seconds) as f64)
            }
        };
        m.at(age, clock, seconds)
    }

    /// Writes where the finger takes a note in this block.
    pub(super) fn guide(&mut self, i: usize, rows: &Rows, head: u64) {
        let s = self.sounding[i];
        let Some(m) = self.moving(i).filter(|_| s.on).map(|m| self.moving[m]) else {
            return;
        };
        let mut course = Course {
            pitch: [0.0; PLACES],
            level: [1.0; PLACES],
        };
        for k in 0..PLACES {
            let at = self.finger(&m, s.by == By::Key, k * PLACE, rows, head);
            (course.pitch[k], course.level[k]) = at;
        }
        if let Some(e) = self.engine_at(s.track as usize, s.slot) {
            for sound in &mut self.engines[e].parts {
                sound.part.set_course(s.order, course);
            }
        }
    }

    /// Before anything happens in the block: where the fingers take the track's notes in it, and
    /// what keys by hand do by themselves.
    pub(super) fn guide_track(&mut self, t: usize, rows: &Rows, head: u64) {
        for i in (0..self.sounding.len()).rev() {
            let Some(s) = self.sounding.get(i).copied() else {
                continue;
            };
            let Some(m) = self.moving(i).filter(|_| s.track as usize == t) else {
                continue;
            };
            if s.by == By::Key {
                let tick = (self.moving[m].age / self.tick_seconds()) as i64;
                if tick >= self.moving[m].end {
                    self.end(i, 0);
                    continue;
                }
                if tick >= self.moving[m].next {
                    self.strike_again(i, 0);
                }
            }
            self.guide(i, rows, head);
        }
    }

    /// The block is over.
    pub(super) fn age_moving(&mut self) {
        let block = BLOCK as f32 / self.rate as f32;
        for m in &mut self.moving {
            m.age += block;
        }
    }

    /// What is to be done first of the track before a time of the clock.
    pub(super) fn next_due(&self, t: usize, before: i64) -> Option<(i64, Due)> {
        let end = self.next_end(t, before);
        let mut due = end.map(|i| (self.sounding[i].end, Due::End(i)));
        if self.moving.is_empty() && self.waiting.is_empty() {
            return due;
        }
        // (A stroke at the same time comes first: it stops the string by itself, or goes on with
        // the note on it.)
        let sooner = |at: i64, due: &Option<(i64, Due)>| {
            at < before && due.as_ref().is_none_or(|(first, _)| at <= *first)
        };
        for (i, w) in self.waiting.iter().enumerate() {
            if w.track as usize == t && sooner(w.cue.starts(), &due) {
                due = Some((w.cue.starts(), Due::Late(i)));
            }
        }
        for (i, s) in self.sounding.iter().enumerate() {
            let ours = s.moving != 0 && s.track as usize == t && s.by == By::Clip;
            let Some(m) = self.moving(i).filter(|_| ours) else {
                continue;
            };
            let next = self.moving[m].next;
            if sooner(next, &due) {
                due = Some((next, Due::Again(i)));
            }
        }
        due
    }

    /// The note before one that is hammered or slid to does not end on the very tick, or just
    /// before it.
    pub(super) fn hold_string(&mut self, t: usize, note: &Note, at: i64) {
        if !goes_on(note) || note.play.late > 0 {
            return;
        }
        for s in &mut self.sounding {
            let ours = s.track as usize == t && s.by == By::Clip && s.string == note.play.string;
            if ours && s.on && s.end <= at && s.end + GAP as i64 >= at {
                s.end = at + 1;
            }
        }
    }

    /// The way of a note of a clip in a pattern: a string rings for two bars at the most.
    pub(super) fn ring(&self, pattern: usize, clip: &ClipPlay, n: usize) -> Way {
        let mut way = clip.way(n);
        if way.rings {
            let bars = 2 * self.play.meter(pattern).rows_per_bar as u32 * ROW as u32;
            way.end = way.end.min(clip.notes[n].play.late as u32 + bars.max(1));
        }
        way
    }

    /// The way of a note of the track's clip at a place of the order list, with what the next
    /// pattern has on the string.
    pub(super) fn way(&self, t: usize, order: usize, n: usize, sequencer: &NativePlayer) -> Way {
        let program = sequencer.program();
        let pattern = program.pattern_at(order).unwrap_or(0);
        let clip = self.play.track(pattern, t).and_then(|p| p.clip.as_deref());
        let Some((clip, note)) = clip.and_then(|c| Some((c, c.notes.get(n)?))) else {
            return Way::default();
        };
        let mut way = self.ring(pattern, clip, n);
        let rows = program.pattern_rows(pattern).unwrap_or(0) as u32 * ROW as u32;
        let end = note.tick as u32 + way.end;
        if !way.last || end + GAP < rows {
            return way;
        }
        let looped = match sequencer.loop_region() {
            Loop::Pattern(at) => at == order,
            Loop::Range { order: at, .. } => at == order,
            Loop::None => false,
        };
        let next = program.pattern_at(order + 1).filter(|_| !looped);
        let next = next.and_then(|p| self.play.track(p, t)?.clip.as_deref());
        let Some(next) = next.filter(|next| next.slot == clip.slot) else {
            return way;
        };
        let first = next.notes.iter().take_while(|n| n.tick as u32 <= GAP);
        let mut first = first.filter(|n| !n.mute && n.play.string == note.play.string);
        if let Some(to) = first.next().filter(|n| n.play.reach != Reach::Struck) {
            let at = rows + to.tick as u32 + to.play.late as u32;
            if at <= end + GAP {
                way.end = at - note.tick as u32;
                way.rings = false;
                if slides_there(to) && note.play.slide_out == SlideOut::None {
                    way.on = far(note, to);
                }
            }
        }
        way
    }

    /// A note of a clip that says how it is played, whose place is reached: it is struck, or waits.
    pub(super) fn cue(&mut self, t: usize, cue: Cue, frame: usize, rows: &Rows, block: &mut Block) {
        if cue.note.play.late > 0 && self.waiting.len() < WAITING {
            let track = t as u8;
            self.waiting.push(Waiting { track, cue });
        } else {
            self.finger_note(t, &cue, None, frame, rows, block);
        }
    }

    /// A note that is under way at a time of the clock where the song goes on.
    pub(super) fn go_on(
        &mut self,
        t: usize,
        cue: Cue,
        now: i64,
        frame: usize,
        rows: &Rows,
        block: &mut Block,
    ) {
        if cue.starts() <= now {
            let since = Some((now - cue.starts()) as f64);
            self.finger_note(t, &cue, since, frame, rows, block);
            return;
        }
        let there = |w: &Waiting| {
            let (a, b) = (&w.cue, &cue);
            w.track as usize == t && (a.place, a.note.pitch) == (b.place, b.note.pitch)
        };
        if self.waiting.len() < WAITING && !self.waiting.iter().any(there) {
            let track = t as u8;
            self.waiting.push(Waiting { track, cue });
        }
    }

    /// A key by hand that says how it is played.
    pub(super) fn finger_key(
        &mut self,
        t: usize,
        slot: u8,
        touch: f32,
        note: &Note,
        rows: &Rows,
        block: &mut Block,
    ) {
        let (long, end) = match note.len {
            0 => (4 * ROW as u16, i32::MAX as u32),
            len => (len, len as u32),
        };
        let cue = Cue {
            by: By::Key,
            note: *note,
            way: Way {
                end,
                long,
                ..Way::default()
            },
            slot,
            touch,
            pattern: 0,
            place: 0,
        };
        self.finger_note(t, &cue, None, 0, rows, block);
    }

    /// The time of a note that waited has come.
    pub(super) fn strike_late(&mut self, w: usize, frame: usize, rows: &Rows, block: &mut Block) {
        let Waiting { track, cue } = self.waiting.swap_remove(w);
        self.finger_note(track as usize, &cue, None, frame, rows, block);
    }

    /// Strikes a note as it says, or goes on with the one before it. `since`: ticks it is under
    /// way already.
    pub(super) fn finger_note(
        &mut self,
        t: usize,
        cue: &Cue,
        since: Option<f64>,
        frame: usize,
        rows: &Rows,
        block: &mut Block,
    ) {
        let (note, play, slot) = (&cue.note, &cue.note.play, cue.slot);
        let Some(e) = self.engine_at(t, slot) else {
            return;
        };
        let live = cue.by == By::Key;
        let at = if live { 0 } else { cue.starts() };
        let end = at - play.late as i64 + cue.way.end as i64;
        // (A drum has no strings, and what a recording is heard through is no guitar.)
        let odd = self.engines[e].is_kit() || self.engines[e].listens;
        let strings = !odd && self.engines[e].parts[0].part.has_strings();
        let seconds = match rows.at(frame) {
            Some(part) if !live => (part.row.sec_per_row / ROW as f64) as f32,
            _ => self.tick_seconds(),
        };
        let mut velocity = note.vel;
        if play.stroke == Stroke::Up {
            velocity = ((velocity as f32 * UP).round() as u8).max(1);
        }
        let mut m = Moving {
            age: since.unwrap_or(0.0) as f32 * seconds - frame as f32 / self.rate as f32,
            ..Moving::of(note, &cue.way, at, end, seconds)
        };
        let mut manner = Manner {
            string: play.string,
            touch: Touch::NONE,
            ..Manner::PLAIN
        };
        let goes = since.is_none() && goes_on(note) && !odd;
        let before = goes.then(|| self.note_before(t, cue)).flatten();
        // (One that is lifted off or has died away by now is nothing to go on with.)
        let gone = |m: &Moving| m.fades > 0.0 || m.play.slide_out != SlideOut::None;
        let before = before.filter(|b| !self.moving(*b).is_some_and(|m| gone(&self.moving[m])));
        if odd {
            manner = Manner::PLAIN;
            m.play = Play::default();
            (m.on, m.from) = (0.0, (0.0, 0.0));
        }
        if strings {
            manner.touch = touch_of(play, Reached::Struck);
        } else if !odd && play.damp != Damp::Open {
            let muffled = if play.damp == Damp::Palm { PALM } else { DEAD };
            (manner.level, manner.force) = (muffled.level, muffled.force);
            m.fades = muffled.seconds;
        }

        let mut order = None;
        if let Some(b) = before {
            // Where the string is now, seen from the new note.
            let old = self.sounding[b];
            let was = self.moving(b).map(|m| self.moving[m]);
            let off = was.map_or(0.0, |was| {
                self.finger(&was, old.by == By::Key, frame, rows, block.head)
                    .0
            });
            let away = old.pitch as f32 + off - note.pitch as f32;
            let reached = match play.reach {
                Reach::Slide => Reached::Slid,
                _ => Reached::Hammered,
            };
            if play.reach == Reach::Slide && away.abs() > 0.05 {
                m.from = (away, slide_seconds(away));
            }
            let engine = &mut self.engines[e];
            if let Some(mut strike) = engine.strike(note.pitch, velocity, cue.touch) {
                strike.start.live = live;
                strike.start.string = play.string;
                if strings {
                    strike.start.touch = Touch {
                        force: force_of(&strike.start),
                        ..touch_of(play, reached)
                    };
                }
                engine.strip.fill(frame);
                engine.last_key = Some(note.pitch);
                let part = &mut engine.parts[strike.part].part;
                let (start, strip) = (&strike.start, &engine.strip);
                if part.slide_note(old.order, start, None, frame, strip, &self.pace) {
                    order = Some(old.order);
                    self.forget(b);
                }
            }
        }
        let order = order.or_else(|| {
            if goes {
                manner.force *= FROM_NOWHERE;
                manner.level *= FROM_NOWHERE.sqrt();
                if play.reach == Reach::Hammer && manner.touch.blow == Blow::Own && strings {
                    manner.touch.blow = Blow::Tap;
                }
            }
            let clock = at as f64 + since.unwrap_or(0.0);
            manner.away = m
                .at(m.age + frame as f32 / self.rate as f32, clock, seconds)
                .0;
            let hit = Hit {
                track: t,
                slot,
                pitch: note.pitch,
                velocity,
                touch: cue.touch,
                frame,
                live,
                slides: since.is_none(),
                manner,
            };
            self.strike(&hit, block.strips)
        });
        let Some(order) = order else {
            return;
        };
        let done = m.between().map_or(0, |ticks| {
            (since.unwrap_or(0.0) / ticks as f64).floor() as u32
        });
        m.strike_after(done);
        let mut id = 0;
        if (m.moves() || live) && self.moving.len() < MOVING {
            self.moves = self.moves.wrapping_add(1).max(1);
            id = self.moves;
            self.moving.push(Moving { id, ..m });
        }
        self.remember(Sounding {
            order,
            by: cue.by,
            track: t as u8,
            slot,
            pitch: note.pitch,
            velocity: note.vel,
            touch: cue.touch,
            id: note.id,
            pattern: cue.pattern,
            tick: note.tick,
            at: cue.place,
            end: if live { i64::MAX } else { end },
            on: true,
            up: false,
            string: if odd { 0 } else { play.string },
            moving: id,
        });
        self.guide(self.sounding.len() - 1, rows, block.head);
    }

    /// The note a hammered or slid one goes on with: that on its string.
    fn note_before(&self, t: usize, cue: &Cue) -> Option<usize> {
        self.sounding.iter().rposition(|s| {
            s.track as usize == t
                && s.by == cue.by
                && s.slot == cue.slot
                && s.string == cue.note.play.string
                && s.on
        })
    }

    /// Stops a string of the track, whichever instrument it was played on.
    pub(super) fn stop_string(&mut self, t: usize, string: u8, frame: usize) {
        for i in (0..self.sounding.len()).rev() {
            let s = &self.sounding[i];
            if s.track as usize == t && s.string == string && s.by != By::Tape {
                self.forget(i);
            }
        }
        for &e in &self.of_track[t] {
            let engine = &mut self.engines[e as usize];
            if !engine.is_awake() {
                continue;
            }
            engine.strip.fill(frame);
            for sound in &mut engine.parts {
                let (part, strip) = (&mut sound.part, &engine.strip);
                part.stop_string(string, frame, strip, &self.pace);
            }
        }
    }

    /// The notes that wait go where their tracks went; those of a track that is gone are not
    /// struck.
    pub(super) fn move_waiting(&mut self, moves: &TrackMoves) {
        self.waiting.retain(|w| !moves.is_gone(w.track));
        for w in &mut self.waiting {
            w.track = moves.to(w.track);
        }
    }

    /// The notes of the track's clips that wait are not struck.
    pub(super) fn drop_waiting(&mut self, t: usize) {
        self.waiting.retain(|w| w.track as usize != t);
    }

    /// The next stroke of a tremolo, or note of a trill.
    pub(super) fn strike_again(&mut self, i: usize, frame: usize) {
        let s = self.sounding[i];
        let Some(m) = self.moving(i) else {
            return;
        };
        let strokes = self.moving[m].strokes + 1;
        self.moving[m].strike_after(strokes);
        let play = self.moving[m].play;
        let Some(e) = self.engine_at(s.track as usize, s.slot).filter(|_| s.on) else {
            return;
        };
        let engine = &mut self.engines[e];
        let strings = engine.parts[0].part.has_strings();
        let odd = strokes % 2 == 1;
        engine.strip.fill(frame);
        if play.trill != 0 {
            // (The finger next to it comes down, and leaves.)
            let to = s.pitch as i32 + if odd { play.trill as i32 } else { 0 };
            let to = to.clamp(0, 127) as u8;
            let Some(mut strike) = engine.strike(to, s.velocity, s.touch) else {
                return;
            };
            strike.start.live = s.by == By::Key;
            strike.start.string = s.string;
            if strings {
                strike.start.touch = Touch {
                    force: force_of(&strike.start),
                    ..touch_of(&play, Reached::Hammered)
                };
            }
            let part = &mut engine.parts[strike.part].part;
            let (start, strip) = (&strike.start, &engine.strip);
            part.slide_note(s.order, start, None, frame, strip, &self.pace);
            return;
        }
        // Down, and lighter up.
        let velocity = match odd {
            true => ((s.velocity as f32 * UP).round() as u8).max(1),
            false => s.velocity,
        };
        let Some(mut strike) = engine.strike(s.pitch, velocity, s.touch) else {
            return;
        };
        strike.start.live = s.by == By::Key;
        strike.start.string = s.string;
        if strings {
            strike.start.touch = touch_of(&play, Reached::Struck);
        }
        let part = &mut engine.parts[strike.part].part;
        part.stop_note(s.order, frame, &engine.strip, &self.pace);
        if self.moving[m].fades > 0.0 {
            // (A muffled one dies anew.)
            self.moving[m].age = -(frame as f32) / self.rate as f32;
        }
        let order = self.begin(e, strike.part, strike.start, frame);
        self.sounding[i].order = order;
    }

    /// The clip of a note that sounds was replaced: the finger does what the new one says.
    pub(super) fn refinger(&mut self, i: usize, note: &Note, way: &Way) {
        let s = self.sounding[i];
        if s.string != note.play.string {
            self.sounding[i].string = note.play.string;
            if let Some(e) = self.engine_at(s.track as usize, s.slot) {
                for sound in &mut self.engines[e].parts {
                    sound.part.set_string(s.order, note.play.string);
                }
            }
        }
        let start = s.at + note.play.late as i64;
        let Some(m) = self.moving(i) else {
            let needs = !note.play.bend.is_none()
                || note.play.vibrato != Shake::None
                || note.play.slide_out != SlideOut::None
                || way.on != 0;
            if needs && self.moving.len() < MOVING {
                self.moves = self.moves.wrapping_add(1).max(1);
                self.sounding[i].moving = self.moves;
                self.moving.push(Moving {
                    id: self.moves,
                    play: Play {
                        // (How it was struck is past.)
                        tremolo: 0,
                        trill: 0,
                        ..note.play
                    },
                    at: start,
                    end: s.end,
                    long: way.long as f32,
                    on: way.on as f32,
                    from: (0.0, 0.0),
                    fades: 0.0,
                    age: 1.0,
                    next: i64::MAX,
                    strokes: 0,
                    hand: 0.3,
                });
            }
            return;
        };
        let m = &mut self.moving[m];
        (m.at, m.end) = (start, s.end);
        (m.long, m.on) = (way.long as f32, way.on as f32);
        m.play = Play {
            tremolo: m.play.tremolo,
            trill: m.play.trill,
            trill_ticks: m.play.trill_ticks,
            ..note.play
        };
        if m.next != i64::MAX || m.between().is_some() {
            let strokes = m.strokes;
            m.strike_after(strokes);
        }
    }
}
