//! Notes of an instrument that somebody blows (`line` in a patch's `playing`) go on from one
//! another on one voice: see [`lines`](crate::midi::lines), which says what is joined.
//!
//! A clip's notes are known before they are played. When one starts, the next two are looked up,
//! over the border of the pattern too, and what becomes of it is remembered ([`Ahead`]); its voice
//! is told each block how long there is until then, by the tempo of that moment. A key by hand has
//! no next note: there the hands show whether they play a line ([`Live`]).

use super::*;
use crate::midi::lines::{tie, Hand, Join, Live, Sung, Tie};

/// Notes that are looked at for the next that is not muted.
const LOOK: usize = 64;

/// The note a track's clips started last, and what comes after it.
#[derive(Clone, Copy, Debug)]
struct Ahead {
    /// What the engine knows it by, and its instrument.
    order: u64,
    slot: u8,
    /// Its pattern's place in the order list.
    place: u16,
    next: Option<Next>,
}

/// The note that goes on from it.
#[derive(Clone, Copy, Debug)]
struct Next {
    /// On the clips' clock.
    at: i64,
    pitch: u8,
    tie: Tie,
}

/// Those who blow, a track each.
pub(super) struct Players {
    ahead: [Option<Ahead>; MAX_TRACKS],
    /// The hands on a track's keys, and the instrument they play.
    live: [(u8, Live); MAX_TRACKS],
    /// Frames since the deck was made.
    now: u64,
}

impl Players {
    pub(super) fn new() -> Players {
        Players {
            ahead: [None; MAX_TRACKS],
            live: [(0, Live::default()); MAX_TRACKS],
            now: 0,
        }
    }

    /// The tracks are at other places, and what comes after their notes with them. The hands
    /// stay at the keys of a place.
    pub(super) fn move_tracks(&mut self, moves: &TrackMoves) {
        moves.sort(&mut self.ahead);
        for (t, ahead) in self.ahead.iter_mut().enumerate() {
            if moves.left_over() >> t & 1 == 1 {
                *ahead = None;
            }
        }
    }

    /// A block is over.
    pub(super) fn next_block(&mut self) {
        self.now += BLOCK as u64;
    }

    fn hands(&mut self, t: usize, slot: u8) -> &mut Live {
        let (of, live) = &mut self.live[t];
        if *of != slot {
            (*of, *live) = (slot, Live::default());
        }
        live
    }
}

impl Deck {
    /// How far the breath of an instrument on a track gives way between two notes, in dB; `None`
    /// if nobody blows it.
    pub(super) fn blown(&self, t: usize, slot: u8) -> Option<f32> {
        self.engines[self.engine_at(t, slot)?].line()
    }

    // ----- clips ------------------------------------------------------------

    /// The two notes after one of a clip, with the ticks from its place to theirs. `place`: of its
    /// pattern in the order list, `n`: its own in the clip.
    fn after(
        &self,
        t: usize,
        place: usize,
        n: usize,
        sequencer: &NativePlayer,
    ) -> [Option<(i64, Note)>; 2] {
        let mut found = [None; 2];
        let program = sequencer.program();
        let clip_at = |place: usize| {
            let pattern = program.pattern_at(place)?;
            let clip = self.play.track(pattern, t)?.clip.as_deref()?;
            Some((pattern, clip))
        };
        let Some((pattern, clip)) = clip_at(place) else {
            return found;
        };
        let Some(note) = clip.notes.get(n) else {
            return found;
        };
        let rows = program.pattern_rows(pattern).unwrap_or(0) as i64;
        // What is repeated has nothing after it.
        let (last, looped) = match sequencer.loop_region() {
            Loop::Pattern(at) => (rows, at == place),
            Loop::Range { order, row1, .. } if order == place => (rows.min(row1 as i64 + 1), true),
            _ => (rows, false),
        };
        let next = clip_at(place + 1).filter(|(_, c)| !looped && c.slot == clip.slot);
        let next = next.map_or(&[][..], |(_, clip)| &clip.notes);
        let here = clip.notes[n + 1..].iter().map(|n| (n.tick as i64, n));
        let here = here.filter(|(tick, _)| *tick < last * ROW).take(LOOK);
        let there = next.iter().map(|n| (rows * ROW + n.tick as i64, n));
        let heard = here.chain(there.take(LOOK)).filter(|(_, n)| !n.mute);
        for (place, (tick, next)) in found.iter_mut().zip(heard) {
            *place = Some((tick - note.tick as i64, *next));
        }
        found
    }

    /// A note of a clip has started, or is not what it was: looks up what goes on from it. `place`,
    /// `n`: as [`after`](Self::after) has them.
    pub(super) fn look_ahead(
        &mut self,
        t: usize,
        order: u64,
        (place, n): (usize, usize),
        frame: usize,
        rows: &Rows,
        block: &Block,
    ) {
        let Some(i) = self.sounding.iter().position(|s| s.order == order && s.on) else {
            return;
        };
        let s = self.sounding[i];
        if self.blown(t, s.slot).is_none() {
            return;
        }
        let mut next = None;
        let clock = self.clock_at(frame, rows, block.head);
        if let ([Some((ticks, y)), z], Some((seconds, _))) =
            (self.after(t, place, n, block.sequencer), clock)
        {
            let seconds = seconds as f64;
            let sung = |key, velocity, start: i64, len: i64| Sung {
                key,
                velocity,
                start: start as f64 * seconds,
                end: (start + len) as f64 * seconds,
            };
            let x = sung(s.pitch, s.velocity, 0, s.end - s.at);
            // (What names a string, or is bent, is played as it says.)
            let plain = y.play.is_plain() && s.string == 0 && s.moving == 0;
            let y = plain.then(|| (y.pitch, sung(y.pitch, y.vel, ticks, y.len as i64)));
            let z = z.map(|(ticks, _)| ticks as f64 * seconds);
            let others = self
                .sounding
                .iter()
                .filter(|o| o.order != order && o.on && (o.track as usize, o.slot) == (t, s.slot));
            let before = others.map(|o| o.end.saturating_sub(s.at)).max();
            let before = before.map_or(f64::MIN, |ticks| ticks as f64 * seconds);
            next = y.and_then(|(pitch, y)| {
                let tie = tie(&x, &y, z, before)?;
                let at = s.at + ticks;
                Some(Next { at, pitch, tie })
            });
        }
        if let Some(Next { at, tie, .. }) = next {
            if tie.join == Join::Slurred {
                // (The next takes the voice while it is still open.)
                self.sounding[i].end = s.end.max(at + 1);
            }
        }
        self.players.ahead[t] = Some(Ahead {
            order,
            slot: s.slot,
            place: place.min(u16::MAX as usize) as u16,
            next,
        });
        self.expect(t, frame, rows, block.head);
    }

    /// Tells the voice of a track's last note how long there is from a frame of the block until the
    /// next goes on from it.
    pub(super) fn expect(&mut self, t: usize, frame: usize, rows: &Rows, head: u64) {
        let Some(Ahead {
            order, slot, next, ..
        }) = self.players.ahead[t]
        else {
            return;
        };
        let clock = self.clock_at(frame, rows, head);
        let Some((next, (seconds, clock))) = next.zip(clock) else {
            return;
        };
        let left = (next.at as f64 - clock) * seconds as f64;
        let Some((depth, e)) = self.blown(t, slot).zip(self.engine_at(t, slot)) else {
            return;
        };
        let part = &mut self.engines[e].parts[0].part;
        if let Some(v) = part.voice_of(order).filter(|_| left >= 0.0) {
            part.expect(v, frame, left as f32, &next.tie, depth, &self.pace);
        }
    }

    /// The clips' notes are not what they were: looks again for what comes after the last one.
    pub(super) fn look_again(&mut self, t: usize, rows: &Rows, block: &Block) {
        let Some(Ahead { order, place, .. }) = self.players.ahead[t].take() else {
            return;
        };
        let Some(s) = self.sounding.iter().find(|s| s.order == order && s.on) else {
            return;
        };
        let pattern = self.play.pattern_of(s.pattern);
        let clip = pattern.and_then(|p| self.play.patterns[p].tracks[t].clip.as_ref());
        if let Some(n) = clip.and_then(|clip| clip.place(s.id)) {
            let part = self.engine_at(t, s.slot);
            let part = part.map(|e| &mut self.engines[e].parts[0].part);
            if let Some(part) = part {
                part.forget_next(order);
            }
            self.look_ahead(t, order, (place as usize, n), 0, rows, block);
        }
    }

    /// Everything of the track's clips is let go.
    pub(super) fn stop_line(&mut self, t: usize) {
        self.players.ahead[t] = None;
    }

    /// Goes on from the last note of the track to this one, which starts at `at`, if they are
    /// joined: its number.
    pub(super) fn go_on_in_line(
        &mut self,
        hit: &Hit,
        at: i64,
        strips: &mut TrackStrips,
    ) -> Option<u64> {
        let ahead = self.players.ahead[hit.track]?;
        let next = ahead.next?;
        if (ahead.slot, next.at, next.pitch) != (hit.slot, at, hit.pitch) {
            return None;
        }
        let last = |s: &Sounding| s.order == ahead.order;
        let i = self.sounding.iter().position(last);
        if next.tie.join == Join::Slurred && !i.is_some_and(|i| self.sounding[i].on) {
            return None;
        }
        let order = self.join(hit, &next.tie, i, None, strips)?;
        if let Some(i) = i {
            self.forget(i);
        }
        Some(order)
    }

    /// Carries the voice of the note before (`i`, if it has not been let go) on to another: its
    /// number. `dip`: see [`Part::go_on`](crate::midi::part::Part::go_on).
    fn join(
        &mut self,
        hit: &Hit,
        tie: &Tie,
        i: Option<usize>,
        dip: Option<(f32, f32)>,
        strips: &mut TrackStrips,
    ) -> Option<u64> {
        let key = |pitch: u8, s: &Sounding| {
            (s.track as usize, s.slot, s.pitch) == (hit.track, hit.slot, pitch) && s.on
        };
        // Somebody else may be on one of the two keys: the voices go by them.
        let mut others = self.sounding.iter().enumerate();
        if others.any(|(o, s)| Some(o) != i && (key(tie.from, s) || key(hit.pitch, s))) {
            return None;
        }
        let e = self.engine_at(hit.track, hit.slot)?;
        let engine = &mut self.engines[e];
        let mut strike = engine.strike(hit.pitch, hit.velocity, hit.touch)?;
        strike.start.live = hit.live;
        engine.strip.fill(hit.frame);
        let part = &mut engine.parts[strike.part].part;
        let (order, frame, start) = (self.order + 1, hit.frame, &strike.start);
        let (strip, pace) = (&engine.strip, &self.pace);
        match tie.join {
            Join::Slurred => part.go_on(tie.from, start, dip, order, frame, strip, pace),
            Join::Tongued => part.tongue(tie.from, start, order, frame, strip, pace),
        }?;
        engine.last_key = Some(hit.pitch);
        engine.strip.idle = false;
        self.order = order;
        strips.wake(hit.track);
        Some(order)
    }

    // ----- by hand ----------------------------------------------------------

    /// A key of an instrument that is blown is struck: the number of its note, if it goes on from
    /// another.
    pub(super) fn blow_key(&mut self, hit: &Hit, strips: &mut TrackStrips) -> Option<u64> {
        let (t, slot) = (hit.track, hit.slot);
        let depth = self.blown(t, slot)?;
        let e = self.engine_at(t, slot)?;
        let mut strike = self.engines[e].strike(hit.pitch, hit.velocity, hit.touch)?;
        strike.start.live = true;
        let (now, rate, pedal) = (self.players.now, self.pace.rate, self.hands[t].pedal);
        let hands = self.players.hands(t, slot);
        let Hand { joins, back } = hands.strike(&strike.start, now, rate, pedal);
        if let Some(back) = back {
            self.sound_again(t, slot, back);
        }
        let tie = joins?;
        let i = self.key_of(t, slot, tie.from);
        if tie.join == Join::Slurred && !i.is_some_and(|i| self.sounding[i].on) {
            return None;
        }
        let order = self.join(hit, &tie, i, Some((depth, tie.weight)), strips)?;
        if let Some(i) = i {
            // Its key is down, but it has no voice of its own.
            (self.sounding[i].on, self.sounding[i].order) = (false, order);
        }
        Some(order)
    }

    /// A key has come up; true if its voice goes back to the note before, whose key is still down.
    pub(super) fn lift_key(&mut self, i: usize, strips: &mut TrackStrips) -> bool {
        let s = self.sounding[i];
        let (t, slot) = (s.track as usize, s.slot);
        let Some(depth) = self.blown(t, slot) else {
            return false;
        };
        let (now, rate) = (self.players.now, self.pace.rate);
        let hand = self.players.hands(t, slot).lift(s.pitch, now, rate);
        let Some((tie, back)) = hand.joins.zip(hand.back) else {
            return false;
        };
        let Some(under) = self.key_of(t, slot, back.key).filter(|_| s.on) else {
            return false;
        };
        let to = self.sounding[under];
        let hit = Hit {
            track: t,
            slot,
            pitch: to.pitch,
            velocity: to.velocity,
            touch: to.touch,
            frame: 0,
            live: true,
            slides: false,
            manner: Manner::PLAIN,
        };
        let dip = Some((depth, tie.weight));
        let Some(order) = self.join(&hit, &tie, Some(i), dip, strips) else {
            return false;
        };
        (self.sounding[under].on, self.sounding[under].order) = (true, order);
        self.forget(i);
        true
    }

    /// Every key of the track has come up.
    pub(super) fn lift_all(&mut self, t: usize) {
        self.players.live[t].1.stop();
    }

    /// Time goes on for the hands: a key that stays down under another is a voice of its own.
    pub(super) fn wait_for_hands(&mut self, t: usize) {
        let (now, rate) = (self.players.now, self.pace.rate);
        let (slot, live) = &mut self.players.live[t];
        let slot = *slot;
        if let Some(back) = live.wait(now, rate) {
            self.sound_again(t, slot, back);
        }
    }

    /// The note of a key by hand.
    fn key_of(&self, t: usize, slot: u8, pitch: u8) -> Option<usize> {
        let ours = |s: &Sounding| {
            s.by == By::Key && !s.up && (s.track as usize, s.slot, s.pitch) == (t, slot, pitch)
        };
        self.sounding.iter().rposition(ours)
    }

    /// Gives a key that is still down a voice again.
    fn sound_again(&mut self, t: usize, slot: u8, back: NoteStart) {
        let i = self.key_of(t, slot, back.key);
        let Some(i) = i.filter(|i| !self.sounding[*i].on) else {
            return;
        };
        if let Some(e) = self.engine_at(t, slot) {
            self.engines[e].strip.fill(0);
            let order = self.begin(e, 0, back, 0);
            (self.sounding[i].on, self.sounding[i].order) = (true, order);
        }
    }
}
