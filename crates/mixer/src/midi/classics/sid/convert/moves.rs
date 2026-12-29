//! The tables that move a value: the pulse width and the cutoff.

use cubed_sid::song::TableRow;

use super::super::text::{Sweep, Table};
use super::{row, shorten, Lost, JUMP, LONGEST};

/// The most rows of the node's tables, and frames of a row.
const ROWS: usize = 8;
const FRAMES: u32 = 255;
/// A step of the pulse width that is heard as little else than a slope, where stairs do not fit.
const STAIR: i32 = 0x80;

/// A table that moves a value: the pulse width in steps of the register, or the cutoff's upper
/// eight bits.
struct Moves {
    name: &'static str,
    /// Where the value begins anew: 4096 or 256.
    round: i32,
    /// The steps of the node's register in one of the table's.
    unit: i32,
}

/// What a table of these does next.
enum Move {
    /// To this value, in the frame.
    Set(i32),
    /// This much a frame, for so many frames.
    By(i32, u32),
}

impl Moves {
    /// Plays a table: `read` gives what stands at a pointer and the pointer behind it.
    fn play(
        &self,
        table: &[TableRow],
        pointer: u8,
        lost: &mut Lost,
        mut read: impl FnMut(usize, &mut Lost) -> Option<(Move, usize)>,
    ) -> Option<Sweep> {
        let mut at = usize::from(pointer);
        let mut start = None;
        let mut value = 0;
        let mut rows: Vec<Leg> = Vec::new();
        let mut seen: Vec<(usize, i32, usize)> = Vec::new();
        let mut back = 0;
        let mut frames = 0;
        let mut ends = false;
        while frames < LONGEST as u32 && rows.len() <= 4 * ROWS {
            if let Some(jump) = row(table, at).filter(|r| r.left == JUMP) {
                at = jump.right.into();
                let same = seen.iter().find(|s| (s.0, s.1) == (at, value));
                if let Some((.., row)) = same {
                    back = row + 1;
                    break;
                }
            }
            let Some((next, behind)) = read(at, lost) else {
                ends = true;
                break;
            };
            seen.push((at, value, rows.len()));
            at = behind;
            match next {
                Move::Set(to) => {
                    // (Where the table begins with a value, that is where the knob stands.)
                    let stays = *start.get_or_insert(to) == to && rows.is_empty() || value == to;
                    value = to;
                    rows.push(Leg {
                        to,
                        frames: 1,
                        step: stays.then_some(0),
                    });
                    frames += 1;
                }
                Move::By(step, mut left) => {
                    start.get_or_insert(0);
                    frames += left;
                    while left > 0 {
                        // As far as it goes without beginning anew.
                        let room = match step {
                            0 => left,
                            1.. => ((self.round - 1 - value) / step) as u32,
                            _ => (value / -step) as u32,
                        };
                        if room == 0 {
                            value = (value + step).rem_euclid(self.round);
                            rows.push(Leg {
                                to: value,
                                frames: 1,
                                step: None,
                            });
                            left -= 1;
                            continue;
                        }
                        let frames = left.min(room);
                        value += step * frames as i32;
                        rows.push(Leg {
                            to: value,
                            frames,
                            step: Some(step),
                        });
                        left -= frames;
                    }
                }
            }
        }
        let start = start?;
        // (One that has rested for ten seconds has come to its end.)
        let rests = |leg: &Leg| leg.step == Some(0);
        let rested: u32 = rows
            .iter()
            .rev()
            .take_while(|l| rests(l))
            .map(|l| l.frames)
            .sum();
        let goes_on = !ends && back == 0 && rested < 500;
        if back == 0 && !goes_on {
            while rows.pop_if(|leg| rests(leg)).is_some() {}
        }
        let one_way = self.one_way(start, &rows).filter(|_| goes_on);
        let (start, mut table) = match one_way {
            Some((knob, table, exact)) => {
                if !exact {
                    lost.say(format!(
                        "the round of its {} table is a little longer or shorter",
                        self.name
                    ));
                }
                (knob, table)
            }
            None => (start, self.joined(start, rows, back, goes_on, lost)),
        };
        if shorten(&mut table, ROWS) {
            lost.say(format!(
                "its {} table is longer than the {ROWS} rows there are",
                self.name
            ));
        }
        let start = start * self.unit;
        // One value that stays is no table.
        if table.rows.iter().all(|(to, _)| *to == start) {
            table.rows.clear();
            table.back = 0;
        }
        Some(Sweep { start, table })
    }

    /// A value that goes one way for ever and comes in again at the other end: the knob, the
    /// table, and whether a round is a whole number of frames. Only the pulse width does it, of
    /// which the node takes the lower twelve bits: a round goes from half of one below the knob
    /// to half of one above it.
    fn one_way(&self, start: i32, legs: &[Leg]) -> Option<(i32, Table<(i32, u32)>, bool)> {
        if self.unit != 1 {
            return None;
        }
        let step = legs.iter().find_map(|leg| leg.step.filter(|s| *s != 0))?;
        // (Rows that stay where they are, at the beginning, are the value being set.)
        let rest = legs.iter().take_while(|leg| leg.to == start).count();
        let mut at = start;
        for leg in &legs[rest..] {
            if (at + step * leg.frames as i32 - leg.to).rem_euclid(self.round) != 0 {
                return None;
            }
            at = leg.to;
        }
        // It is at `start` when the rests are over: so much earlier it began.
        let before: u32 = legs[..rest].iter().map(|leg| leg.frames).sum();
        if before > 1 {
            return None;
        }
        let half = self.round / 2 * step.signum();
        let frames = (f64::from(self.round) / f64::from(step.abs())).round() as u32;
        let parts = frames.div_ceil(FRAMES);
        let knob = (start - step * before as i32 + half).rem_euclid(self.round);
        let mut rows = vec![(knob - half, 0)];
        let mut done = 0;
        for part in 1..=parts {
            let until = frames * part / parts;
            let way = i64::from(2 * half) * i64::from(until) / i64::from(frames);
            rows.push((knob - half + way as i32, until - done));
            done = until;
        }
        let table = Table { rows, back: 1 };
        let exact = self.round % step == 0;
        (table.rows.len() <= ROWS).then_some((knob, table, exact))
    }

    /// Legs at one speed as one, and long ones in parts that the node has room for.
    fn joined(
        &self,
        start: i32,
        legs: Vec<Leg>,
        mut back: usize,
        goes_on: bool,
        lost: &mut Lost,
    ) -> Table<(i32, u32)> {
        let mut joined: Vec<Leg> = Vec::new();
        let mut round = 0;
        for (i, leg) in legs.into_iter().enumerate() {
            let entry = i + 1 == back;
            if entry {
                round = joined.len() + 1;
            }
            match joined.last_mut() {
                Some(row) if !entry && leg.step.is_some() && row.step == leg.step => {
                    row.to = leg.to;
                    row.frames += leg.frames;
                }
                _ => joined.push(leg),
            }
        }
        back = if back == 0 { 0 } else { round };
        // A table may come round to the same rows at another place of its own.
        let round = if goes_on { goes_round(&joined) } else { None };
        if let Some((first, length)) = round {
            joined.truncate(first + length);
            back = first + 1;
        } else {
            if joined.len() > ROWS && slopes(&mut joined, &mut back, STAIR / self.unit) {
                lost.say(format!(
                    "small stairs of its {} table are slopes",
                    self.name
                ));
            }
            if goes_on {
                back = drifts(&mut joined);
                lost.say(format!(
                    "its {} table drifts for ever: it stays in one of its first rounds",
                    self.name
                ));
            }
        }
        let mut table = Table {
            rows: Vec::new(),
            back: 0,
        };
        let mut from = start;
        for (i, leg) in joined.into_iter().enumerate() {
            if i + 1 == back {
                table.back = table.rows.len() + 1;
            }
            let mut left = leg.frames;
            while left > 0 {
                let part = left.min(FRAMES);
                left -= part;
                let to = match leg.step {
                    None => leg.to,
                    Some(_) => leg.to - (leg.to - from) * left as i32 / leg.frames as i32,
                };
                table.rows.push((to * self.unit, part));
            }
            from = leg.to;
        }
        table
    }
}

/// For a table that swings and lands somewhere else each time: cut off where such a round ends
/// that there is room for, and where to go back to then (from 1).
fn drifts(legs: &mut Vec<Leg>) -> usize {
    let same = |a: &Leg, b: &Leg| a.step == b.step && a.frames == b.frames;
    let up = |leg: &&Leg| leg.step.is_some_and(|s| s > 0);
    let down = |leg: &&Leg| leg.step.is_some_and(|s| s < 0);
    for length in 2..ROWS {
        let swings = |first: &usize| {
            let Some(rounds) = legs.get(*first..first + 3 * length) else {
                return false;
            };
            let round = &rounds[..length];
            let both = round.iter().any(|l| up(&l)) && round.iter().any(|l| down(&l));
            both && rounds
                .iter()
                .zip(&rounds[length..])
                .all(|(a, b)| same(a, b))
        };
        if let Some(first) = (0..=ROWS - length).find(swings) {
            legs.truncate(first + length);
            return first + 1;
        }
    }
    0
}

/// Small stairs, a jump and a rest, as slopes: half the rows, and fewer where they go on alike.
fn slopes(legs: &mut Vec<Leg>, back: &mut usize, most: i32) -> bool {
    let before = legs.len();
    let mut i = 1;
    while i + 1 < legs.len() {
        let (last, jump, rest) = (legs[i - 1], legs[i], legs[i + 1]);
        let small = (jump.to - last.to).abs() <= most;
        // (A rest that the table goes back to stays a row of its own.)
        if jump.step.is_none() && rest.step == Some(0) && small && *back != i + 2 {
            legs[i].frames += rest.frames;
            legs.remove(i + 1);
            if *back > i + 1 {
                *back -= 1;
            }
        }
        i += 1;
    }
    let mut i = 2;
    while i < legs.len() {
        let way = |i: usize| (legs[i].to - legs[i - 1].to, legs[i].frames as i32);
        let ((a, long), (b, last)) = (way(i - 1), way(i));
        let small = a.abs().min(b.abs()) <= most;
        if a * last == b * long && a != 0 && small && *back != i + 1 {
            legs[i - 1].to = legs[i].to;
            legs[i - 1].frames += legs[i].frames;
            legs[i - 1].step = Some(a.signum() * (a / long).abs().max(1));
            legs.remove(i);
            if *back > i + 1 {
                *back -= 1;
            }
        } else {
            i += 1;
        }
    }
    legs.len() < before
}

/// A part of a sweep: where it goes, in how many frames, and how far in each. Without a step it
/// jumps there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Leg {
    to: i32,
    frames: u32,
    step: Option<i32>,
}

/// The first leg of those that repeat to the end, and how many they are.
fn goes_round(legs: &[Leg]) -> Option<(usize, usize)> {
    // (The last may have been cut off.)
    let legs = &legs[..legs.len().saturating_sub(1)];
    let repeats = |&(first, length): &(usize, usize)| {
        let round = legs.get(first..).unwrap_or(&[]);
        round.len() >= 2 * length + 1 && round.iter().zip(&round[length..]).all(|(a, b)| a == b)
    };
    let lengths = |first| (1..=ROWS - first).map(move |length| (first, length));
    (0..ROWS).flat_map(lengths).find(repeats)
}

pub(super) fn pulse(table: &[TableRow], pointer: u8, lost: &mut Lost) -> Option<Sweep> {
    let width = Moves {
        name: "pulse",
        round: 4096,
        unit: 1,
    };
    width.play(table, pointer, lost, |at, _| {
        let row = row(table, at)?;
        let next = match row.left {
            0 => return None,
            0x80.. => Move::Set(i32::from(row.left & 0x0F) << 8 | i32::from(row.right)),
            frames => Move::By((row.right as i8).into(), frames.into()),
        };
        Some((next, at + 1))
    })
}

/// What a filter table says beside its cutoff.
#[derive(Default)]
pub(super) struct Filter {
    /// The kind (low 1, band 2, high 4), the resonance, and which voices go through it.
    pub set: Option<(u8, u8, u8)>,
}

pub(super) fn filter(table: &[TableRow], pointer: u8, lost: &mut Lost) -> (Filter, Option<Sweep>) {
    let mut filter = Filter::default();
    let cutoff = Moves {
        name: "filter",
        round: 256,
        unit: 8,
    };
    let sweep = cutoff.play(table, pointer, lost, |at, lost| {
        let here = row(table, at)?;
        match here.left {
            0x80.. => {
                let kind = here.left >> 4 & 7;
                let set = (kind, here.right >> 4, here.right & 7);
                match filter.set {
                    None => filter.set = Some(set),
                    Some(first) if first != set => {
                        lost.say("its filter table changes the kind of filter or its resonance")
                    }
                    _ => {}
                }
                // A cutoff behind it belongs to the same frame.
                match row(table, at + 1) {
                    Some(next) if next.left == 0 => Some((Move::Set(next.right.into()), at + 2)),
                    _ => Some((Move::By(0, 1), at + 1)),
                }
            }
            0 => Some((Move::Set(here.right.into()), at + 1)),
            frames => Some((Move::By((here.right as i8).into(), frames.into()), at + 1)),
        }
    });
    (filter, sweep)
}
