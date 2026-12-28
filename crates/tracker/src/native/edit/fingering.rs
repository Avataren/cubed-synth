//! Where on a fretboard notes are played: the cheapest way for a hand through all of them.
//!
//! The notes are taken by the ticks they start on. For each such event the ways to finger it are
//! listed (each note on a string of its own, the stopped ones within a hand's reach) and priced:
//! low places before high ones, few fingers, no string left out in the middle of a chord, an open
//! string only where the hand is near the nut. Then the ways are walked through in time (dynamic
//! programming over the way and the place of the hand, the best [`BEAM`] kept): moving the hand
//! costs, less over a rest, a string that still sounds is left alone, and a note that is hammered
//! or slid to lies on the string it comes from.
//!
//! Notes that have a string keep it, and the others are found around them.
//!
//! It is asked for (`suggest_strings`), but for one case: a note that has a string and is moved to
//! a pitch that the string does not have gets another one, or none where there is none.

use std::collections::HashSet;

use serde_json::{json, Value};

use super::convert::pitch_name;
use super::fields::{self, PlaySet};
use super::notes::NotesEdit;
use super::{Changes, NativeDoc, NoteSet};
use crate::edit::json::Res;
use crate::native::clip::{note_order, Note};
use crate::native::tab::{overtone, Damp, Fretboard, Harmonic, Play, Reach, MAX_FRET, MAX_STRINGS};

/// Notes that start so close to the first of them are one chord (a strum that was played).
const TOGETHER: u32 = 24;
/// The ways of one event that are looked at.
const WAYS: usize = 24;
/// Steps of the search for them.
const STEPS: usize = 3000;
/// The ways up to a place that are kept.
const BEAM: usize = 64;
/// The frets a hand reaches from its first finger's: a finger each, and one more for a stretch.
const REACH: u8 = 4;
/// Where the hand may be before it has stopped anything.
const FIRST_HANDS: u8 = 12;
/// A quarter note, for what is short and what is long.
const BEAT: f32 = 960.0;

// The prices. What they are is what they do to the shapes in `tests/native_clips/fingering.rs`.
/// Of a note no string plays, and more for the outer ones of a chord.
const UNPLAYED: f32 = 200.0;
const OUTER: f32 = 10.0;
/// Of a fret the hand is up the neck, for a single note and for a chord.
const HIGH: f32 = 0.03;
const HIGH_CHORD: f32 = 0.12;
/// Of each finger of a chord, of one that lies over several strings, and of one too many.
const FINGER: f32 = 0.25;
const BARRE: f32 = 0.6;
const FIFTH_FINGER: f32 = 25.0;
/// Of strings left out between two of a chord, and of each of them.
const GAP: f32 = 1.5;
const GAP_STRING: f32 = 0.1;
/// Of a higher note on a thicker string within a chord.
const CROSSED: f32 = 1.0;
/// Of the hand's fourth and fifth fret.
const FAR_FINGER: f32 = 0.12;
const STRETCH: f32 = 1.0;
/// Of an open string in a chord (it costs no finger), and of one while the hand is up the neck.
const OPEN: f32 = 0.1;
const OPEN_FAR_OFF: f32 = 0.35;
/// Of an open string in a quick line of a bass: a closed shape goes to every other root, and the
/// hand can damp it.
const OPEN_BASS: f32 = 0.27;
/// Of moving the hand at all, and of each fret; and for a chord, for which it is lifted anyway.
const MOVE: f32 = 0.9;
const MOVE_FRET: f32 = 0.7;
const MOVE_CHORD: f32 = 0.3;
const MOVE_CHORD_FRET: f32 = 0.2;
/// Of the way from string to string.
const SKIP: f32 = 0.12;
/// Of ending a note that still sounds: a held one, and one that is left ringing.
const CUT_HELD: f32 = 8.0;
const CUT_RINGING: f32 = 3.0;
/// Of a note that is reached on the string from another string than it.
const TORN: f32 = 40.0;
/// Of a natural harmonic that is not on an open string.
const NOT_OPEN: f32 = 12.0;

/// A place on the board.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Spot {
    /// 0: no string plays it.
    string: u8,
    /// None of a fixed note that its string does not have.
    fret: Option<u8>,
}

/// One way to finger an event.
#[derive(Clone, Debug)]
struct Way {
    /// For each of its notes.
    spots: Vec<Spot>,
    /// The lowest and the highest fret that is stopped; none with open strings alone.
    span: Option<(u8, u8)>,
    cost: f32,
}

/// The notes of one event and its ways.
struct Event {
    /// Where its notes are in the list.
    notes: std::ops::Range<usize>,
    ways: Vec<Way>,
}

/// A way through the notes so far.
#[derive(Clone, Debug)]
struct Path {
    cost: f32,
    way: usize,
    /// The fret under the first finger.
    hand: u8,
    /// Where it came from among the paths of the event before.
    from: usize,
    /// What each string sounds.
    busy: [Sound; MAX_STRINGS],
    /// The string of the last note (of a chord the thinnest).
    last: u8,
}

/// The strings of `notes` (by tick) on `board`: of those with a string their own, of the others
/// the ones found, 0 where none can play it; one that has a string never loses it. `free` says for each whether it is to be found: those
/// that are not and have no string are passed over, and stay without.
fn finger(board: &Fretboard, notes: &[Note], free: &[bool]) -> Vec<u8> {
    let mut out: Vec<u8> = notes.iter().map(|n| n.play.string).collect();
    // What takes part.
    let part: Vec<(usize, Note, bool)> = notes
        .iter()
        .zip(free)
        .enumerate()
        .map(|(i, (n, free))| (i, *n, *free))
        .filter(|(_, n, free)| *free || n.play.string != 0)
        .collect();
    if !part.iter().any(|p| p.2) {
        return out;
    }
    let mut events: Vec<Event> = Vec::new();
    let mut start = 0;
    while start < part.len() {
        let first = part[start].1.tick as u32;
        let len = part[start..].partition_point(|p| p.1.tick as u32 <= first + TOGETHER);
        let notes = start..start + len;
        events.push(Event {
            ways: ways(board, &part[notes.clone()]),
            notes,
        });
        start += len;
    }

    // The walk: for each event the paths that end in it.
    let mut paths: Vec<Vec<Path>> = Vec::with_capacity(events.len());
    for (i, event) in events.iter().enumerate() {
        let notes = &part[event.notes.clone()];
        let before = i.checked_sub(1).map(|b| (&events[b], &paths[b]));
        let since = before.map_or(0, |(b, _)| {
            notes[0].1.tick as u32 - part[b.notes.start].1.tick as u32
        });
        paths.push(step(board, notes, event, before.map(|b| b.1), since));
    }

    // The cheapest, back to its start.
    let ends = paths.last().map_or(&[][..], |p| p);
    let mut at = (0..ends.len())
        .min_by(|a, b| ends[*a].cost.total_cmp(&ends[*b].cost))
        .unwrap_or(0);
    for (event, paths) in events.iter().zip(&paths).rev() {
        let Some(path) = paths.get(at) else { break };
        let spots = &event.ways[path.way].spots;
        let notes = &part[event.notes.clone()];
        // (Where a note would lose its string all stay as they are: somebody found a way.)
        let loses = |((_, n, _), spot): (&(usize, Note, bool), &Spot)| {
            spot.string == 0 && n.play.string != 0
        };
        if !notes.iter().zip(spots).any(loses) {
            for ((i, _, free), spot) in notes.iter().zip(spots) {
                if *free {
                    out[*i] = spot.string;
                }
            }
        }
        at = path.from;
    }
    out
}

/// Whether it is a bass: four to six strings, and none as high as a guitar's.
fn is_bass(board: &Fretboard) -> bool {
    (4..=6).contains(&board.strings()) && board.tuning.iter().all(|key| *key <= 48)
}

/// The paths one event further, the best first.
fn step(
    board: &Fretboard,
    notes: &[(usize, Note, bool)],
    event: &Event,
    before: Option<&Vec<Path>>,
    since: u32,
) -> Vec<Path> {
    let start = Path {
        cost: 0.0,
        way: 0,
        hand: 0,
        from: 0,
        busy: [Sound::default(); MAX_STRINGS],
        last: 0,
    };
    let start = vec![start];
    let before = before.unwrap_or(&start);
    // (There is always time to move the hand over a rest.)
    let hurry = (BEAT / (since.max(1) as f32)).clamp(0.4, 1.0);
    let single = notes.len() == 1;
    let bass = if is_bass(board) {
        OPEN_BASS * hurry
    } else {
        0.0
    };
    let mut found: Vec<(f32, usize, u8, usize)> = Vec::new();
    for (w, way) in event.ways.iter().enumerate() {
        let hands = |now: u8| match way.span {
            // (An open string leaves the hand where it is: at the start that is anywhere.)
            None if now == 0 => (1, FIRST_HANDS),
            None => (now, now),
            Some((low, high)) => (high.saturating_sub(REACH).max(1).min(low), low),
        };
        let mut best: [Option<(f32, usize)>; 40] = [None; 40];
        for (f, path) in before.iter().enumerate() {
            let along = path.cost + way.cost + between(notes, way, path);
            let (from, to) = hands(path.hand);
            for hand in from..=to {
                let mut cost = along;
                if path.hand != 0 && hand != path.hand {
                    let slid = notes
                        .iter()
                        .any(|n| matches!(n.1.play.reach, Reach::Slide | Reach::Shift));
                    let far = hand.abs_diff(path.hand) as f32;
                    let (all, fret) = match single {
                        true => (MOVE, MOVE_FRET),
                        false => (MOVE_CHORD, MOVE_CHORD_FRET),
                    };
                    cost += if slid {
                        0.1
                    } else {
                        (all + fret * far) * hurry
                    };
                }
                let up = hand.saturating_sub(1) as f32;
                cost += up * if single { HIGH } else { HIGH_CHORD };
                for spot in way.spots.iter().filter(|s| s.string != 0) {
                    cost += match spot.fret {
                        None => 0.0,
                        Some(0) if single => bass + up * OPEN_FAR_OFF,
                        Some(0) => OPEN + up * OPEN_FAR_OFF,
                        Some(f) => match f.saturating_sub(hand) {
                            0..=2 => 0.0,
                            3 => FAR_FINGER,
                            // (Up the neck the frets are closer.)
                            _ => STRETCH * if hand > 9 { 0.5 } else { 1.0 },
                        },
                    };
                }
                let best = &mut best[hand as usize % 40];
                if best.is_none_or(|b| cost < b.0) {
                    *best = Some((cost, f));
                }
            }
        }
        let hands = best.iter().enumerate();
        found.extend(
            hands.filter_map(|(hand, b)| b.map(|(cost, from)| (cost, w, hand as u8, from))),
        );
    }
    found.sort_by(|a, b| a.0.total_cmp(&b.0));
    found.truncate(BEAM);
    found
        .into_iter()
        .map(|(cost, w, hand, from)| {
            let mut path = Path {
                cost,
                way: w,
                hand,
                from,
                ..before[from].clone()
            };
            let mut last = 0;
            for ((_, n, _), spot) in notes.iter().zip(&event.ways[w].spots) {
                if let Some(busy) = path.busy.get_mut((spot.string as usize).wrapping_sub(1)) {
                    *busy = Sound::of(n);
                    last = if last == 0 {
                        spot.string
                    } else {
                        last.min(spot.string)
                    };
                }
            }
            path.last = if last == 0 { path.last } else { last };
            debug_assert!(path.last <= board.strings().max(MAX_STRINGS as u8));
            path
        })
        .collect()
}

/// What a string sounds: until when, and whether it was only left ringing.
#[derive(Clone, Copy, Debug, Default)]
struct Sound {
    end: u32,
    ringing: bool,
    pitch: u8,
}

impl Sound {
    fn of(n: &Note) -> Sound {
        let end = match n.play.ring {
            true => n.end().max(n.tick as u32 + 2 * BEAT as u32),
            false => n.end(),
        };
        Sound {
            end,
            ringing: n.play.ring,
            pitch: n.pitch,
        }
    }
}

/// What it costs to come from `path` to a way.
fn between(notes: &[(usize, Note, bool)], way: &Way, path: &Path) -> f32 {
    let mut cost = 0.0;
    for ((_, n, free), spot) in notes.iter().zip(&way.spots) {
        if spot.string == 0 || !*free {
            continue;
        }
        let there = path.busy[(spot.string as usize - 1) % MAX_STRINGS];
        // (A little over is how legato is played, and a bit of a key held too long. The same
        // note once more takes nothing away.)
        let cuts = there.end > n.tick as u32 + TOGETHER && there.pitch != n.pitch;
        if cuts && n.play.reach == Reach::Struck {
            cost += if there.ringing { CUT_RINGING } else { CUT_HELD };
        }
        if n.play.reach != Reach::Struck && notes.len() == 1 && path.last != 0 {
            cost += TORN * f32::from(u8::from(path.last != spot.string));
        }
    }
    if let ([_], [spot]) = (notes, way.spots.as_slice()) {
        if spot.string != 0 && path.last != 0 {
            cost += SKIP * spot.string.abs_diff(path.last).saturating_sub(1) as f32;
        }
    }
    cost
}

/// The ways to finger the notes of one event, the cheapest [`WAYS`].
fn ways(board: &Fretboard, notes: &[(usize, Note, bool)]) -> Vec<Way> {
    let mut spots: Vec<Option<Spot>> = Vec::with_capacity(notes.len());
    let mut used = 0u32;
    let mut span: Option<(u8, u8)> = None;
    for (_, n, free) in notes {
        spots.push((!*free).then(|| {
            let fret = board.held(n.pitch, &n.play);
            used |= 1 << n.play.string;
            if let Some(f) = fret.filter(|f| *f > 0 && n.play.damp != Damp::Dead) {
                span = Some(span.map_or((f, f), |(a, b)| (a.min(f), b.max(f))));
            }
            Spot {
                string: n.play.string,
                fret,
            }
        }));
    }
    // (Fixed ones that no hand can hold do not bind the others.)
    if span.is_some_and(|(a, b)| b - a > REACH) {
        span = None;
    }
    // The deepest first: it has the fewest places.
    let mut order: Vec<usize> = (0..notes.len()).filter(|i| spots[*i].is_none()).collect();
    order.sort_by_key(|i| notes[*i].1.pitch);
    let mut search = Search {
        board,
        notes,
        order,
        spots,
        found: Vec::new(),
        steps: 0,
    };
    for leave in 0..=search.order.len() {
        search.steps = 0;
        search.go(0, used, span, leave);
        if !search.found.is_empty() {
            break;
        }
    }
    let mut ways = search.found;
    ways.sort_by(|a, b| a.cost.total_cmp(&b.cost));
    ways.truncate(WAYS);
    ways
}

struct Search<'a> {
    board: &'a Fretboard,
    notes: &'a [(usize, Note, bool)],
    /// The notes to place, in the order they are.
    order: Vec<usize>,
    spots: Vec<Option<Spot>>,
    found: Vec<Way>,
    steps: usize,
}

impl Search<'_> {
    /// Places the `i`th note and those after it. `leave`: how many may stay without a string.
    fn go(&mut self, i: usize, used: u32, span: Option<(u8, u8)>, leave: usize) {
        self.steps += 1;
        if self.steps > STEPS {
            return;
        }
        let Some(&at) = self.order.get(i) else {
            let spots: Vec<Spot> = self.spots.iter().map(|s| s.unwrap_or(NOWHERE)).collect();
            let cost = self.price(&spots, span);
            self.found.push(Way { spots, span, cost });
            return;
        };
        let n = &self.notes[at].1;
        if let Some(pitch) = n.play.stopped(n.pitch) {
            for string in 1..=self.board.strings() {
                let Some(fret) = self.board.fret(string, pitch) else {
                    continue;
                };
                if used & (1 << string) != 0 {
                    continue;
                }
                let next = match fret {
                    0 => span,
                    f => Some(span.map_or((f, f), |(a, b)| (a.min(f), b.max(f)))),
                };
                if next.is_some_and(|(a, b)| b - a > REACH) {
                    continue;
                }
                self.spots[at] = Some(Spot {
                    string,
                    fret: Some(fret),
                });
                self.go(i + 1, used | (1 << string), next, leave);
                self.spots[at] = None;
            }
        }
        if leave > 0 {
            self.spots[at] = Some(NOWHERE);
            self.go(i + 1, used, span, leave - 1);
            self.spots[at] = None;
        }
    }

    /// What a way costs by itself, wherever the hand comes from.
    fn price(&self, spots: &[Spot], span: Option<(u8, u8)>) -> f32 {
        let mut cost = 0.0;
        let pitch = |i: usize| self.notes[i].1.pitch;
        let (low, high) =
            (0..spots.len()).fold((127, 0), |(a, b), i| (a.min(pitch(i)), b.max(pitch(i))));
        for (i, spot) in spots.iter().enumerate() {
            let n = &self.notes[i].1;
            if spot.string == 0 {
                let outer = pitch(i) == low || pitch(i) == high;
                cost += UNPLAYED + if outer { OUTER } else { 0.0 };
            } else if n.play.harmonic == Harmonic::Natural && spot.fret != Some(0) {
                cost += NOT_OPEN;
            }
        }
        if spots.len() < 2 {
            return cost;
        }
        // The strings from the thickest, with what is stopped there.
        let mut strings: Vec<(u8, u8, u8)> = spots
            .iter()
            .enumerate()
            .filter_map(|(i, s)| Some((s.string, s.fret?, pitch(i))))
            .filter(|s| s.0 != 0)
            .collect();
        strings.sort_unstable_by_key(|s| std::cmp::Reverse(s.0));
        for pair in strings.windows(2) {
            let out = (pair[0].0 - pair[1].0).saturating_sub(1);
            cost += GAP * f32::from(out.min(1)) + GAP_STRING * f32::from(out);
            cost += CROSSED * f32::from(u8::from(pair[0].2 > pair[1].2));
        }
        // The fingers: the first one may lie over the strings, if none under it is open.
        let Some((first, _)) = span else { return cost };
        let stopped = strings.iter().filter(|s| s.1 > 0).count();
        let under = |s: &&(u8, u8, u8)| s.1 == first;
        let flat = strings.iter().filter(under).count();
        let covers = strings.iter().skip_while(|s| s.1 != first).all(|s| s.1 > 0);
        let fingers = if flat > 1 && covers {
            cost += BARRE;
            stopped - flat + 1
        } else {
            stopped
        };
        cost + FINGER * fingers as f32 + FIFTH_FINGER * fingers.saturating_sub(4) as f32
    }
}

const NOWHERE: Spot = Spot {
    string: 0,
    fret: None,
};

/// Whether a note has a string that its pitch is not on.
fn misplaced(board: &Fretboard, n: &Note) -> bool {
    n.play.string != 0 && board.held(n.pitch, &n.play).is_none()
}

/// How many notes about one that needs a string are looked at.
const NEAR: usize = 12;

/// Gives those of `notes` that `may` be changed and are on a string that does not have their
/// pitch another one, or none, among the others that sound with them.
pub(super) fn refit(board: &Fretboard, notes: &mut [Note], may: impl Fn(usize) -> bool) {
    if !(notes.iter().enumerate()).any(|(i, n)| misplaced(board, n) && may(i)) {
        return;
    }
    let mut order: Vec<usize> = (0..notes.len()).collect();
    order.sort_by(|a, b| note_order(&notes[*a], &notes[*b]));
    let mut free: Vec<bool> = Vec::with_capacity(notes.len());
    for &i in &order {
        free.push(may(i) && misplaced(board, &notes[i]));
        if free[free.len() - 1] {
            notes[i].play.string = 0;
        }
    }
    // Stretch by stretch: a moved note does not need the whole clip looked through.
    let mut from = 0;
    while let Some(first) = free[from..].iter().position(|f| *f).map(|i| from + i) {
        let mut last = first;
        while let Some(next) = free[last + 1..].iter().take(2 * NEAR).position(|f| *f) {
            last += next + 1;
        }
        let here = first.saturating_sub(NEAR)..(last + 1 + NEAR).min(order.len());
        let part: Vec<Note> = order[here.clone()].iter().map(|i| notes[*i]).collect();
        let strings = finger(board, &part, &free[here.clone()]);
        for (i, string) in order[here].iter().zip(strings) {
            notes[*i].play.string = string;
        }
        from = last + 1;
    }
    // One pitch sounds twice at a time only on two strings: whatever no hand reaches there gets
    // any string that is left, or one of the two would be gone.
    let longest = notes.iter().map(|n| n.len).max().unwrap_or(0);
    for at in 0..order.len() {
        let n = notes[order[at]];
        if !free[at] || n.play.string != 0 {
            continue;
        }
        let from = n.tick.saturating_sub(longest);
        let from = order.partition_point(|i| notes[*i].tick < from);
        let with: Vec<Note> = (order[from..].iter().map(|i| notes[*i]).enumerate())
            .take_while(|(_, o)| (o.tick as u32) < n.end())
            .filter(|(i, o)| from + i != at && o.end() > n.tick as u32)
            .map(|(_, o)| o)
            .collect();
        if with.iter().any(|o| o.pitch == n.pitch) {
            let left = |string: &u8| {
                let play = Play {
                    string: *string,
                    ..n.play
                };
                board.held(n.pitch, &play).is_some()
                    && with.iter().all(|o| o.play.string != *string)
            };
            notes[order[at]].play.string = (1..=board.strings()).find(left).unwrap_or(0);
        }
    }
}

/// Gives notes their old strings back where the new ones would cut or remove one: one pitch
/// sounds twice at a time only on two strings.
fn keep_apart(notes: &[Note], strings: &mut [u8]) {
    let mut order: Vec<usize> = (0..notes.len()).collect();
    order.sort_by_key(|i| (notes[*i].pitch, notes[*i].tick));
    loop {
        // (Each round gives some back, and as they were none was in the way of another.)
        let mut back = false;
        for (at, &i) in order.iter().enumerate() {
            let meets = |j: &&usize| {
                notes[**j].pitch == notes[i].pitch && (notes[**j].tick as u32) < notes[i].end()
            };
            for &j in order[at + 1..].iter().take_while(meets) {
                let apart = strings[i] != strings[j] && strings[i] != 0 && strings[j] != 0;
                for n in [i, j] {
                    if !apart && strings[n] != notes[n].play.string {
                        strings[n] = notes[n].play.string;
                        back = true;
                    }
                }
            }
        }
        if !back {
            return;
        }
    }
}

/// Finds strings on `board` for those of `notes` (by tick) that are `free`, around the strings
/// the others have; 0 for one that none can play.
pub fn finger_notes(board: &Fretboard, notes: &mut [Note], free: &[bool]) {
    let mut strings = finger(board, notes, free);
    keep_apart(notes, &mut strings);
    for (n, string) in notes.iter_mut().zip(strings) {
        n.play.string = string;
    }
}

/// What [`NativeDoc::suggest_strings`] did.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Fingered {
    /// How many notes got a string, or another one.
    pub set: usize,
    /// The ids of the notes that no string can play.
    pub out: Vec<u32>,
}

impl NativeDoc {
    fn board_of(&self, channel: usize) -> Res<&Fretboard> {
        self.fretboard(channel).ok_or_else(|| {
            format!("track {channel} has no fretboard yet (set_fretboard gives it one)")
        })
    }

    /// Finds strings for the notes of a track's clip that have none (`ids`: for these alone;
    /// `all`: also for those that have one).
    pub fn suggest_strings(
        &mut self,
        pattern: usize,
        channel: usize,
        ids: Option<&[u32]>,
        all: bool,
    ) -> Res<(Fingered, Changes)> {
        self.check_track(pattern, channel)?;
        let board = self.board_of(channel)?;
        let clip = self
            .clip_ref(pattern, channel)
            .ok_or("there is no clip on this track")?;
        let named: Option<HashSet<u32>> = ids.map(|ids| ids.iter().copied().collect());
        if let Some(named) = &named {
            let there: HashSet<u32> = clip.notes.iter().map(|n| n.id).collect();
            if let Some(id) = named.iter().filter(|id| !there.contains(id)).min() {
                return Err(format!("the clip has no note {id}"));
            }
        }
        let free: Vec<bool> = clip
            .notes
            .iter()
            .map(|n| {
                named.as_ref().is_none_or(|ids| ids.contains(&n.id)) && (all || n.play.string == 0)
            })
            .collect();
        let mut strings = finger(board, &clip.notes, &free);
        keep_apart(&clip.notes, &mut strings);
        let mut done = Fingered::default();
        let mut edit = NotesEdit::default();
        for ((n, free), string) in clip.notes.iter().zip(&free).zip(strings) {
            if *free && string == 0 {
                done.out.push(n.id);
            }
            if *free && string != n.play.string {
                done.set += usize::from(string != 0);
                edit.set.push(NoteSet {
                    id: n.id,
                    play: Some(PlaySet::To(Play { string, ..n.play })),
                    ..NoteSet::default()
                });
            }
        }
        let (_, changes) = self.edit_notes(pattern, channel, &edit)?;
        Ok((done, changes))
    }

    /// Puts a note on another string, or at another fret, or both: a string alone keeps the
    /// pitch, a fret is that of a tab (of a natural harmonic where the string is touched).
    /// Returns the note as it is then.
    pub fn finger_note(
        &mut self,
        pattern: usize,
        channel: usize,
        id: u32,
        string: Option<u8>,
        fret: Option<u8>,
    ) -> Res<(Note, Changes)> {
        self.check_track(pattern, channel)?;
        let board = self.board_of(channel)?;
        let clip = self
            .clip_ref(pattern, channel)
            .ok_or("there is no clip on this track")?;
        let n = clip.notes.iter().find(|n| n.id == id);
        let mut n = *n.ok_or_else(|| format!("the clip has no note {id}"))?;
        n.play.string = match string.unwrap_or(n.play.string) {
            0 => return Err(format!("note {id} is on no string yet: 'string' is needed")),
            s => s,
        };
        let s = n.play.string;
        let open = board
            .open(s)
            .ok_or_else(|| format!("there is no string {s} (1 to {})", board.strings()))?;
        let last = board.frets - board.capo;
        match fret {
            Some(fret) => {
                if fret > last {
                    return Err(format!("the last fret is {last}, not {fret}"));
                }
                let up = match n.play.harmonic {
                    Harmonic::None => fret,
                    Harmonic::Natural => {
                        if !n.play.touch(fret) {
                            return Err(format!("there is no harmonic over fret {fret}"));
                        }
                        overtone(n.play.partial)
                    }
                    _ => fret + overtone(n.play.partial),
                };
                n.pitch = open
                    .checked_add(up)
                    .filter(|p| *p < 128)
                    .ok_or_else(|| format!("fret {fret} of string {s} is above every key"))?;
            }
            None => {
                let held = board.held(n.pitch, &n.play);
                if n.play.harmonic == Harmonic::Natural && held != Some(0) {
                    return Err(format!(
                        "the open string {s} has no {} as this harmonic: 'fret' says which one there",
                        pitch_name(n.pitch)
                    ));
                }
                if held.is_none() {
                    // (Of a harmonic the string below it is what must be there.)
                    let pitch = n.play.stopped(n.pitch).unwrap_or(0);
                    let name = pitch_name(pitch);
                    return Err(match pitch.checked_sub(open) {
                        Some(fret) => format!(
                            "{name} would be fret {fret} of string {s}, and the last is {last}"
                        ),
                        None => {
                            format!("{name} is below string {s}, which is {}", pitch_name(open))
                        }
                    });
                }
            }
        }
        let taken = |o: &&Note| o.id != id && o.tick == n.tick && o.play.string == s;
        if let Some(o) = clip.notes.iter().find(taken) {
            return Err(format!("string {s} plays {} there", pitch_name(o.pitch)));
        }
        let edit = NotesEdit {
            set: vec![NoteSet {
                id,
                pitch: Some(n.pitch),
                play: Some(PlaySet::To(n.play)),
                ..NoteSet::default()
            }],
            ..NotesEdit::default()
        };
        let (_, changes) = self.edit_notes(pattern, channel, &edit)?;
        Ok((n, changes))
    }

    pub(super) fn op_suggest_strings(&mut self, op: &Value) -> Res<Value> {
        fields::only(op, &["pattern", "channel", "ids", "all"])?;
        let (pattern, channel) = (fields::index(op, "pattern")?, fields::index(op, "channel")?);
        let ids = match op.get("ids").is_some_and(|v| !v.is_null()) {
            true => Some(fields::ids(op, "ids")?),
            false => None,
        };
        let all = fields::opt_switch(op, "all")?.unwrap_or(false);
        let (done, changes) = self.suggest_strings(pattern, channel, ids.as_deref(), all)?;
        Ok(json!({"set": done.set, "out": done.out, "changed": changes.to_json()}))
    }

    pub(super) fn op_finger_note(&mut self, op: &Value) -> Res<Value> {
        fields::only(op, &["pattern", "channel", "id", "string", "fret"])?;
        let (pattern, channel) = (fields::index(op, "pattern")?, fields::index(op, "channel")?);
        let id = fields::req_whole(op, "id", 1, u32::MAX as i64)? as u32;
        let string = fields::opt_whole(op, "string", 1, MAX_STRINGS as i64)?;
        let fret = fields::opt_whole(op, "fret", 0, MAX_FRET as i64)?;
        if (string, fret) == (None, None) {
            return Err("'string' or 'fret' is needed".to_owned());
        }
        let (n, changes) = self.finger_note(
            pattern,
            channel,
            id,
            string.map(|s| s as u8),
            fret.map(|f| f as u8),
        )?;
        let board = self.board_of(channel)?;
        Ok(json!({
            "id": id,
            "pitch": n.pitch,
            "string": n.play.string,
            "fret": board.stopped(n.pitch, &n.play),
            "changed": changes.to_json(),
        }))
    }
}
