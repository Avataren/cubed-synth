//! Where the bars of a tab come to lie: on the rows of a song's patterns, and those in its order.

use cubed_midi::file::Division;
use cubed_midi::TempoMap;
use cubed_tab::score::MasterBar;
use cubed_tracker::native::MAX_CELLS;

use super::music::Music;
use crate::songs::midi_import::grid::{self, Span, TempoPlan, MAX_PATTERNS, MAX_ROWS};
use crate::songs::midi_import::read::{Losses, Scale, TICKS_PER_ROW};

/// A bar and the tick of the song it starts at.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Piece {
    pub bar: usize,
    pub start: u64,
}

pub(super) struct Plan {
    /// By start.
    pub pieces: Vec<Piece>,
    pub spans: Vec<Span>,
    /// The spans as they are played.
    pub order: Vec<usize>,
    /// The bars that found no room.
    pub cut: usize,
    /// How many end between two rows.
    pub uneven: usize,
}

/// The rows of a quarter note on which every bar begins, if there are such.
pub(super) fn rows_per_quarter(bars: &[MasterBar]) -> u8 {
    let fits = |rows: &u8| {
        bars.iter().all(|b| {
            let length = b.length() * cubed_tab::Frac::whole(*rows as i64);
            length.denominator() == 1
        })
    };
    [4, 8, 6, 3].into_iter().find(fits).unwrap_or(4)
}

/// The metre of a bar as musicians write it: one of the same is no change.
fn metre(bar: &MasterBar) -> (u16, u16, Option<cubed_tab::Frac>) {
    (bar.beats, bar.unit, bar.short)
}

impl Plan {
    /// Every bar once, for a new song: a pattern for each stretch that is played in one go, with
    /// new ones where a section or a metre begins and `at` the bars that need one. What comes
    /// again is in the order.
    pub fn once(music: &Music, bars_per_pattern: usize, at: &[usize], tracks: usize) -> Plan {
        let count = music.bars.len();
        let mut begins = vec![false; count + 1];
        begins[0] = true;
        let mut mark = |bar: usize| begins[bar.min(count)] = true;
        at.iter().for_each(|bar| mark(*bar));
        for (i, pair) in music.bars.windows(2).enumerate() {
            if !pair[1].section.is_empty() || metre(&pair[0]) != metre(&pair[1]) {
                mark(i + 1);
            }
        }
        let mut played = vec![false; count];
        for (i, bar) in music.order.iter().enumerate() {
            played[*bar] = true;
            let next = music.order.get(i + 1).copied();
            if next != Some(bar + 1) {
                mark(bar + 1);
                next.into_iter().for_each(&mut mark);
            }
        }
        // (Those that nobody plays stay together.)
        for (i, pair) in played.windows(2).enumerate() {
            if pair[0] != pair[1] {
                mark(i + 1);
            }
        }

        let row_ticks = TICKS_PER_ROW;
        let ticks = |a: usize, b: usize| (music.starts[b] - music.starts[a]) as u64;
        // A song has so many cells and no more, notes or not.
        let most_rows = (MAX_CELLS / tracks.max(1)) as u64;
        let mut plan = Plan {
            pieces: Vec::with_capacity(count),
            spans: Vec::new(),
            order: Vec::new(),
            cut: 0,
            uneven: 0,
        };
        // The spans of each bar that begins some.
        let mut first: Vec<Option<(usize, usize)>> = vec![None; count];
        let (mut bar, mut row) = (0, 0u64);
        while bar < count {
            let stop = (bar + 1..count).find(|b| begins[*b]).unwrap_or(count);
            // So many bars as fit; and rather two halves than a bar left over.
            let fits = |n: &usize| ticks(bar, bar + n) <= MAX_ROWS * row_ticks;
            let left = stop - bar;
            let most = (1..=left.min(bars_per_pattern)).rev().find(fits);
            let mut n = most.unwrap_or(1);
            if n >= 8 && left > n && left - n < 4 {
                n = (n / 2).next_multiple_of(4);
            }
            let long = ticks(bar, bar + n);
            let rows = long.div_ceil(row_ticks).max(1);
            let parts = rows.div_ceil(MAX_ROWS) as usize;
            if plan.spans.len() + parts > MAX_PATTERNS || row + rows > most_rows {
                plan.cut = count - bar;
                break;
            }
            plan.uneven += usize::from(!long.is_multiple_of(row_ticks));
            first[bar] = Some((plan.spans.len(), parts));
            for b in bar..bar + n {
                let start = row * row_ticks + ticks(bar, b);
                plan.pieces.push(Piece { bar: b, start });
            }
            for part in 0..parts as u64 {
                let from = part * MAX_ROWS;
                let name = match (music.bars[bar].section.trim(), part) {
                    ("", 0) => format!("Bar {}", bar + 1),
                    (section, 0) => section.to_owned(),
                    _ => format!("Bar {} ({})", bar + 1, part + 1),
                };
                plan.spans.push(Span {
                    start: row + from,
                    rows: (rows - from).min(MAX_ROWS),
                    meter: meter(&music.bars[bar], music.rows_per_quarter()),
                    name,
                });
            }
            row += rows;
            bar += n;
        }
        for bar in &music.order {
            if let Some((span, parts)) = first[*bar] {
                if plan.order.len() + parts > MAX_PATTERNS {
                    plan.cut = plan.cut.max(1);
                    break;
                }
                plan.order.extend(span..span + parts);
            }
        }
        if plan.order.is_empty() {
            plan.order.push(0);
        }
        plan
    }

    /// The bars one after another as they are played, for an open song that has its own order.
    pub fn unrolled(music: &Music) -> (Vec<Piece>, u64) {
        let mut at = 0u64;
        let mut pieces = Vec::with_capacity(music.order.len());
        for bar in &music.order {
            pieces.push(Piece {
                bar: *bar,
                start: at,
            });
            at += (music.starts[bar + 1] - music.starts[*bar]) as u64;
        }
        (pieces, at)
    }

    pub fn rows(&self) -> u64 {
        self.spans.last().map_or(1, |s| s.start + s.rows)
    }

    /// The tick of the song where a bar is first.
    pub fn tick_of(&self, bar: usize) -> Option<u64> {
        self.pieces.iter().find(|p| p.bar == bar).map(|p| p.start)
    }
}

/// The meter of a pattern of such bars.
fn meter(bar: &MasterBar, rows_per_quarter: u8) -> cubed_tracker::native::Meter {
    // (A unit that is no power of two is a tuplet's: its bar is taken as it is long.)
    let unit = bar.unit.max(1);
    let (beats, power) = match unit.is_power_of_two() {
        true => (bar.beats, unit.trailing_zeros()),
        false => {
            let quarters = bar.length().to_f64().ceil();
            (quarters as u16, 2)
        }
    };
    let beats = beats.clamp(1, 255) as u8;
    grid::meter(beats, power.min(7) as u8, rows_per_quarter).0
}

/// The tempo of the bars where they lie: its changes in ticks of the song, in microseconds a
/// quarter note.
pub(super) fn tempos(music: &Music, pieces: &[Piece]) -> Vec<(u64, u32)> {
    // Through the bars from the first to the last: `(tick, tempo, whether it glides on)`.
    let mut line: Vec<(u32, f64, bool)> = vec![(0, music.tempo, false)];
    let quarter = cubed_tab::Frac::whole(music.quarter as i64);
    for (i, bar) in music.bars.iter().enumerate() {
        let (start, end) = (music.starts[i], music.starts[i + 1]);
        for change in &bar.tempos {
            let ticks = (change.at * quarter).round().clamp(0, 1 << 24) as u32;
            let tick = start.saturating_add(ticks).min(end);
            match line.last_mut().filter(|l| l.0 >= tick) {
                Some(last) => (last.1, last.2) = (change.bpm, change.glides),
                None => line.push((tick, change.bpm, change.glides)),
            }
        }
    }
    let at = |tick: u32| {
        let i = line.partition_point(|l| l.0 <= tick).max(1) - 1;
        let (from, bpm, glides) = line[i];
        match line.get(i + 1).filter(|_| glides) {
            Some(to) => {
                let part = (tick - from) as f64 / (to.0 - from).max(1) as f64;
                bpm + (to.1 - bpm) * part
            }
            None => bpm,
        }
    };
    let mut out: Vec<(u64, u32)> = Vec::new();
    let mut put = |tick: u64, bpm: f64| {
        let us = (60e6 / bpm.max(1.0)).round().clamp(1.0, 60e6) as u32;
        match out.last_mut() {
            Some(last) if last.1 == us => {}
            Some(last) if last.0 == tick => last.1 = us,
            _ => out.push((tick, us)),
        }
    };
    for piece in pieces {
        let (start, end) = (music.starts[piece.bar], music.starts[piece.bar + 1]);
        let first = line.partition_point(|l| l.0 <= start);
        let last = line.partition_point(|l| l.0 < end);
        put(piece.start, at(start));
        let mut from = start;
        for i in first..=last.max(first) {
            let to = line.get(i).filter(|_| i < last).map_or(end, |l| l.0);
            // A gliding tempo goes by rows, by fewer steps if it is a very long way.
            if line[line.partition_point(|l| l.0 <= from).max(1) - 1].2 {
                let step = (TICKS_PER_ROW as u32).max((to - from) / 256);
                let mut tick = from + step;
                while tick < to {
                    put(piece.start + (tick - start) as u64, at(tick));
                    tick += step;
                }
            }
            if i < last {
                put(piece.start + (to - start) as u64, at(to));
            }
            from = to;
        }
    }
    out
}

/// Plans the tempo of so many rows. `speed` as for a MIDI file: that of an open song.
pub(super) fn tempo(
    tempos: &[(u64, u32)],
    rows_per_quarter: u8,
    rows: u64,
    speed: Option<u32>,
    lost: &mut Losses,
) -> TempoPlan {
    let quarter = TICKS_PER_ROW as u16 * rows_per_quarter as u16;
    let division = Division::TicksPerQuarter(quarter);
    let map = TempoMap::new(division, tempos);
    let scale = Scale::new(division, rows_per_quarter);
    grid::tempo(tempos, &map, &scale, rows, speed, lost)
}

/// How long the song is in seconds, repeats and all.
pub(super) fn seconds(music: &Music, tempos: &[(u64, u32)], pieces: &[Piece]) -> f64 {
    let map = TempoMap::new(Division::TicksPerQuarter(music.quarter as u16), tempos);
    let mut of_bar = vec![0.0; music.bars.len()];
    for p in pieces {
        let end = p.start + (music.starts[p.bar + 1] - music.starts[p.bar]) as u64;
        of_bar[p.bar] = map.seconds_at(end) - map.seconds_at(p.start);
    }
    let all: f64 = music.order.iter().map(|b| of_bar[*b]).sum();
    (all * 1e3).round() / 1e3
}

/// A song that does not go straight on finds another tempo than the one it left: the cells that
/// say it again where a pattern begins.
pub(super) fn again(plan: &Plan, tempo: &mut TempoPlan) {
    if tempo.cells.is_empty() {
        return;
    }
    let at = |row: u64| {
        let i = tempo.cells.partition_point(|c| c.0 <= row).max(1) - 1;
        tempo.cells[i].1
    };
    let ends = |s: &Span| at(s.start + s.rows - 1);
    let mut more = Vec::new();
    // (The song may play round.)
    let round = plan.order.iter().skip(1).chain(plan.order.first());
    for (a, b) in plan.order.iter().zip(round) {
        let (a, b) = (&plan.spans[*a], &plan.spans[*b]);
        if ends(a) != at(b.start) {
            more.push((b.start, at(b.start)));
        }
    }
    tempo.cells.extend(more);
    // (Of two on a row the first, which is the same.)
    tempo.cells.sort_by_key(|c| c.0);
    tempo.cells.dedup_by_key(|c| c.0);
}
