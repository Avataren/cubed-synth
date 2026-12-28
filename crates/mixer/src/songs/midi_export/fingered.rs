//! What the hands of a tab do ([`Play`](cubed_tracker::native::tab::Play)), in the words of a
//! MIDI file.
//!
//! A file knows keys, how long they are held, and one wheel for each channel. So a string that
//! rings is a key that is held, a tremolo and a trill are many keys, a palm is a short note, and
//! a hammered note a softer one. Where the finger takes the pitch along (a bend, a slide, a
//! vibrato) the wheel goes where the player's finger does, as long as nothing else sounds on the
//! channel: a chord has one wheel, and what bends one note of it would bend them all. With a
//! channel for each string ([`ExportOptions::strings`](super::ExportOptions::strings)) every note
//! has its own.

use cubed_tracker::native::tab::{Damp, Stroke};
use cubed_tracker::native::Note;

use super::Written;
use crate::songs::native_deck::fingers::{Moving, UP};
use crate::songs::native_play::ways::{self, goes_on, Way};

/// Between two values of the wheel: 8 ms at 120 beats a minute.
const STEP: usize = 15;
/// What a hammered note has of its velocity: a file strikes it anew.
const HAMMERED: f32 = 0.8;
/// How long a note under the palm and a dead one are held, in seconds, and what a dead one has of
/// its velocity.
const PALM: f32 = 0.2;
const DEAD: (f32, f32) = (0.05, 0.7);

/// A note of a clip on which something says how it is played.
#[derive(Clone, Copy, Debug)]
pub(super) struct Fingered {
    pub note: Note,
    /// The clip time of its place.
    pub place: u64,
    /// Two bars, which a string rings at most.
    pub rings: u32,
    pub tick_seconds: f32,
    pub transpose: i32,
}

impl Fingered {
    fn starts(&self) -> u64 {
        self.place + self.note.play.late as u64
    }
}

/// What becomes of them.
#[derive(Debug, Default)]
pub(super) struct Spread {
    pub notes: Vec<Written>,
    /// Where the wheel goes, in semitones, by tick; nothing if it stays.
    pub wheel: Vec<(u64, f32)>,
    /// Notes whose wheel would have moved others.
    pub stiff: usize,
    /// Notes past the keys.
    pub past: usize,
}

/// The notes of one channel. `others`: what else is on it. `start` and `end` give the tick of a
/// clip time at which something starts and ends.
pub(super) fn spread(
    list: &mut [Fingered],
    others: &[Written],
    start: impl Fn(u64) -> u64,
    end: impl Fn(u64) -> u64,
) -> Spread {
    let mut out = Spread::default();
    if list.is_empty() {
        return out;
    }
    list.sort_by_key(|f| f.place);
    let mut all: Vec<Way> = list
        .iter()
        .map(|f| {
            let mut way = ways::alone(&f.note);
            if way.rings {
                way.end = way.end.min(f.note.play.late as u32 + f.rings.max(1));
            }
            way
        })
        .collect();
    ways::link(list.iter().map(|f| (f.place, &f.note)), &mut all);

    /// One of the notes, or one of the others, in ticks.
    struct Span {
        on: u64,
        off: u64,
        of: Option<usize>,
    }
    let mut spans: Vec<Span> = Vec::with_capacity(list.len() + others.len());
    spans.extend(others.iter().map(|n| Span {
        on: n.on,
        off: n.off,
        of: None,
    }));
    for (i, (f, way)) in list.iter().zip(&all).enumerate() {
        let play = &f.note.play;
        let (from, to) = (f.starts(), f.place + way.end as u64);
        let seconds = |s: f32| (s / f.tick_seconds.max(1e-6)) as u64;
        let mut vel = f.note.vel as f32;
        if play.stroke == Stroke::Up {
            vel *= UP;
        }
        if goes_on(&f.note) {
            vel *= HAMMERED;
        }
        let to = match play.damp {
            Damp::Open => to,
            Damp::Palm => to.min(from + seconds(PALM)),
            Damp::Dead => {
                vel *= DEAD.1;
                to.min(from + seconds(DEAD.0))
            }
        };
        let to = to.max(from + 1);
        let key = |away: i32| {
            let key = f.note.pitch as i32 + f.transpose + away;
            u8::try_from(key).ok().filter(|k| *k < 128)
        };
        let between = match (play.trill, play.tremolo) {
            (0, 0) => to - from,
            (0, ticks) => ticks.max(20) as u64,
            _ => play.trill_ticks.max(20) as u64,
        };
        let (mut at, mut stroke) = (from, 0);
        while at < to {
            let odd = stroke % 2 == 1;
            // (None comes so late that it is cut off as it begins.)
            let next = at + between;
            let until = if next + between / 2 < to { next } else { to };
            let away = if odd { play.trill as i32 } else { 0 };
            let vel = if odd { vel * UP } else { vel };
            match key(away) {
                Some(key) => out.notes.push(Written {
                    on: start(at),
                    off: end(until),
                    key,
                    vel: vel.round().clamp(1.0, 127.0) as u8,
                }),
                None => out.past += 1,
            }
            (at, stroke) = (until, stroke + 1);
        }
        spans.push(Span {
            on: start(from),
            off: end(to),
            of: Some(i),
        });
    }

    spans.sort_by_key(|s| s.on);
    // Where the finger takes a note, step by step; nothing if it stays.
    let moved = |span: &Span| -> Vec<(u64, f32)> {
        let Some(i) = span.of else { return Vec::new() };
        let (f, way) = (&list[i], &all[i]);
        let long = (f.place + way.end as u64).saturating_sub(f.starts());
        let finger = Moving::of(&f.note, way, 0, long as i64, f.tick_seconds);
        if !finger.moves() {
            return Vec::new();
        }
        let at = |since: u64| {
            let pitch = finger.at(since as f32 * f.tick_seconds, since as f64, f.tick_seconds);
            (start(f.starts() + since), pitch.0)
        };
        (0..long).step_by(STEP).map(at).collect()
    };
    let mut wheel: Vec<(u64, f32)> = Vec::new();
    let mut busy = 0;
    let mut rest = spans.as_slice();
    while let Some(first) = rest.first() {
        let (chord, later) = rest.split_at(rest.partition_point(|s| s.on == first.on));
        rest = later;
        let ends = chord.iter().map(|s| s.off).max().unwrap_or(0);
        let alone = busy <= first.on && later.first().is_none_or(|s| s.on >= ends);
        busy = busy.max(ends);
        let ways: Vec<_> = chord.iter().map(&moved).collect();
        // (A chord that slides or bends as one has one wheel to do it with.)
        if alone && ways.iter().all(|way| alike(way, &ways[0])) && !ways[0].is_empty() {
            wheel.extend(&ways[0]);
        } else {
            // (Each note begins with the wheel at rest.)
            wheel.push((first.on, 0.0));
            out.stiff += ways.iter().filter(|w| !w.is_empty()).count();
        }
    }
    if wheel.iter().any(|w| w.1 != 0.0) {
        out.wheel = wheel;
    }
    out
}

/// Whether two fingers go the same way: nobody hears them apart.
fn alike(a: &[(u64, f32)], b: &[(u64, f32)]) -> bool {
    const APART: f32 = 0.15;
    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| (a.1 - b.1).abs() < APART)
}

/// The wheel of a lane and that of the fingers, together.
pub(super) fn both(lane: &[(u64, f32)], fingers: &[(u64, f32)]) -> Vec<(u64, f32)> {
    let mut ticks: Vec<u64> = lane.iter().chain(fingers).map(|m| m.0).collect();
    ticks.sort_unstable();
    ticks.dedup();
    let at = |moves: &[(u64, f32)], tick: u64| {
        let i = moves.partition_point(|m| m.0 <= tick);
        i.checked_sub(1).map_or(0.0, |i| moves[i].1)
    };
    let sum = |tick: u64| {
        let lane = at(lane, tick);
        at(fingers, tick) + if lane.is_nan() { 0.0 } else { lane }
    };
    ticks.into_iter().map(|t| (t, sum(t))).collect()
}
