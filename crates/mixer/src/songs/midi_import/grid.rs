//! Where the bars of a file fall on rows and patterns, and its tempo on cells.

use cubed_midi::TempoMap;
use cubed_tracker::native::Meter;

use super::read::{Loss, Losses, Read, Scale, TICKS_PER_ROW};

pub(crate) const MAX_ROWS: u64 = 256;
pub(crate) const MAX_PATTERNS: usize = 4096;
/// The slowest and fastest tempo a song can have.
pub(super) const BPM: (f64, f64) = (32.0, 255.0);

/// A pattern to be, or a place in the order list of an open song.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Span {
    /// The song's row it starts at, counted from the start of the file.
    pub start: u64,
    pub rows: u64,
    pub meter: Meter,
    pub name: String,
}

impl Span {
    pub fn ticks(&self) -> (u64, u64) {
        let start = self.start * TICKS_PER_ROW;
        (start, start + self.rows * TICKS_PER_ROW)
    }
}

/// The pattern a tick is in: the last for one past the end.
pub(crate) fn span_at(spans: &[Span], tick: u64) -> usize {
    let row = tick / TICKS_PER_ROW;
    spans.partition_point(|s| s.start <= row).max(1) - 1
}

/// A stretch of the file in one time signature.
struct Stretch {
    /// In rows.
    start: f64,
    bar: f64,
    /// The bars before it.
    bars: u64,
    meter: Meter,
}

/// The first row of bar `i` of a stretch. A bar that starts between two rows starts on the
/// first, so that nothing of it is left in the pattern before.
fn bar_row(s: &Stretch, i: u64) -> u64 {
    (s.start + i as f64 * s.bar + 1e-6) as u64
}

pub(crate) fn meter(beats: u8, power: u8, rows_per_quarter: u8) -> (Meter, f64) {
    let whole = 4.0 * rows_per_quarter as f64;
    let part = whole / (1u32 << power) as f64;
    let bar = beats as f64 * part;
    let rows_per_bar = bar.round().clamp(1.0, 256.0) as u16;
    // Six eighths are two beats.
    let compound = power >= 3 && beats > 3 && beats.is_multiple_of(3);
    let beat = if compound { 3.0 * part } else { part };
    let fits = |rows: f64| (1.0..=32.0).contains(&rows) && rows.fract() == 0.0;
    let beat = [beat, part, 2.0 * part, 4.0 * part]
        .into_iter()
        .find(|b| fits(*b) && rows_per_bar.is_multiple_of(*b as u16))
        .unwrap_or(1.0);
    let meter = Meter {
        rows_per_beat: beat as u8,
        rows_per_bar,
    };
    (meter, bar)
}

fn stretches(file: &Read, scale: &Scale) -> Vec<Stretch> {
    let (first, bar) = meter(4, 2, scale.rows_per_quarter);
    let mut out = vec![Stretch {
        start: 0.0,
        bar,
        bars: 0,
        meter: first,
    }];
    for (tick, beats, power) in &file.signatures {
        let start = scale.rows(*tick);
        let (meter, bar) = meter(*beats, *power, scale.rows_per_quarter);
        let last = &out[out.len() - 1];
        let into = (start - last.start) / last.bar;
        // The same again on a bar line says nothing new.
        let on_a_line = (into - into.round()).abs() * last.bar < 1e-3;
        if last.meter == meter && last.bar == bar && on_a_line {
            continue;
        }
        let bars = last.bars + (into - 1e-6).ceil().max(0.0) as u64;
        if (start - last.start) < 1e-3 {
            out.pop();
        }
        out.push(Stretch {
            start,
            bar,
            bars,
            meter,
        });
    }
    out
}

/// How many bars the file has up to a row.
pub(super) fn bars(file: &Read, scale: &Scale, end: u64) -> usize {
    let all = stretches(file, scale);
    let at = all.partition_point(|s| s.start < end as f64).max(1) - 1;
    let s = &all[at];
    let more = ((end as f64 - s.start) / s.bar - 1e-3).ceil().max(0.0) as usize;
    (s.bars as usize).saturating_add(more)
}

/// The time signatures of the file up to a row, each once, as musicians write them.
pub(super) fn signatures(file: &Read, scale: &Scale, end: u64) -> Vec<(u8, u16)> {
    let mut all: Vec<(u64, u8, u8)> = file.signatures.clone();
    if all.first().is_none_or(|s| s.0 > 0) {
        all.insert(0, (0, 4, 2));
    }
    let mut out = Vec::new();
    for (i, (tick, beats, power)) in all.iter().enumerate() {
        let replaced = all.get(i + 1).is_some_and(|next| next.0 == *tick);
        let one = (*beats, 1u16 << power);
        if !replaced && (scale.rows(*tick) < end as f64 || i == 0) && !out.contains(&one) {
            out.push(one);
        }
    }
    out
}

/// The patterns of the file up to a row: `bars` bars each, fewer where they would be too
/// long. They end before that row where a song can not have so many.
pub(super) fn spans(file: &Read, scale: &Scale, bars: u64, end: u64) -> Vec<Span> {
    let all = stretches(file, scale);
    for bars in [bars, u64::MAX] {
        if let Some(spans) = try_spans(&all, bars, end) {
            return named(spans, file, scale);
        }
    }
    let end = longest_end(&all, end);
    let spans = try_spans(&all, u64::MAX, end).unwrap_or_default();
    named(spans, file, scale)
}

/// The most that [`try_spans`] can do with the longest patterns.
fn longest_end(all: &[Stretch], end: u64) -> u64 {
    let (mut can, mut cannot) = (1, end);
    while cannot - can > 1 {
        let middle = can + (cannot - can) / 2;
        if try_spans(all, u64::MAX, middle).is_some() {
            can = middle;
        } else {
            cannot = middle;
        }
    }
    can
}

/// `None`: there would be too many. The names are the bars' numbers.
fn try_spans(all: &[Stretch], bars: u64, end: u64) -> Option<Vec<Span>> {
    let mut out: Vec<Span> = Vec::new();
    for (k, s) in all.iter().enumerate() {
        let next = all.get(k + 1).map(|n| bar_row(n, 0));
        let stop = next.unwrap_or(u64::MAX);
        // Patterns of a row or two are no use to anybody.
        let least = (4.0 / s.bar).ceil().max(1.0) as u64;
        let step = bars
            .max(least)
            .min(((MAX_ROWS as f64 / s.bar) as u64).max(1));
        let mut i = 0;
        loop {
            let start = bar_row(s, i);
            if start >= stop {
                break;
            }
            if start >= end.max(1) {
                return Some(out);
            }
            // The last one ends with a bar.
            let mut n = step;
            if bar_row(s, i.saturating_add(step)) > end {
                let left = ((end as f64 - s.start) / s.bar - 1e-6).ceil() as u64;
                n = left.saturating_sub(i).clamp(1, step);
            }
            let to = bar_row(s, i + n).clamp(start + 1, stop);
            let mut from = start;
            while from < to {
                let rows = (to - from).min(MAX_ROWS);
                if out.len() == MAX_PATTERNS {
                    return None;
                }
                let bar = s.bars + i + 1;
                let part = (from - start) / MAX_ROWS;
                out.push(Span {
                    start: from,
                    rows,
                    meter: s.meter,
                    name: if part == 0 {
                        format!("Bar {bar}")
                    } else {
                        format!("Bar {bar} ({})", part + 1)
                    },
                });
                from += rows;
            }
            i += n;
        }
    }
    Some(out)
}

/// Names the patterns that start where the file has a marker after it.
fn named(mut spans: Vec<Span>, file: &Read, scale: &Scale) -> Vec<Span> {
    let mut last = None;
    for (tick, text) in &file.markers {
        let row = scale.tick(*tick) / TICKS_PER_ROW;
        let at = spans.partition_point(|s| s.start <= row).max(1) - 1;
        if spans.get(at).is_some_and(|s| s.start == row) && last != Some(at) {
            spans[at].name = text.clone();
            last = Some(at);
        }
    }
    spans
}

/// The meter most of the rows have.
pub(crate) fn common_meter(spans: &[Span]) -> Meter {
    let mut found: Vec<(Meter, u64)> = Vec::new();
    for s in spans {
        match found.iter_mut().find(|f| f.0 == s.meter) {
            Some(f) => f.1 += s.rows,
            None => found.push((s.meter, s.rows)),
        }
    }
    // The first of several.
    found
        .iter()
        .rev()
        .max_by_key(|f| f.1)
        .map_or_else(Meter::default, |f| f.0)
}

/// The tempo of a song: its own, its speed, and the `Fxx` that change it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct TempoPlan {
    pub bpm: f64,
    pub speed: u32,
    /// `(row, tempo)`; if there is one there is one at row 0 too, so that a song that plays
    /// round begins as it did.
    pub cells: Vec<(u64, u8)>,
}

/// How far the song may get ahead of the file or behind it, in seconds: too little to hear
/// where nothing plays along.
const MOST_DRIFT: f64 = 0.02;

/// Plans the tempo of rows `0..rows` from its changes (the first at tick 0) and the map of them.
/// `speed`: that of an open song, which stays; else the
/// one that makes the tempo the file's own, or if that is too slow or too fast for a song
/// throughout, half or double.
pub(crate) fn tempo(
    tempos: &[(u64, u32)],
    map: &TempoMap,
    scale: &Scale,
    rows: u64,
    speed: Option<u32>,
    lost: &mut Losses,
) -> TempoPlan {
    let end = rows * TICKS_PER_ROW;
    let used = tempos
        .iter()
        .take_while(|t| t.0 == 0 || scale.tick(t.0) < end);
    let used: Vec<(u64, u32)> = used.copied().collect();
    let slowest = used.iter().map(|t| t.1).max().unwrap_or(500_000);
    let fastest = used.iter().map(|t| t.1).min().unwrap_or(500_000);
    let own = 24.0 / scale.rows_per_quarter as f64;
    let bpm = |us: u32, speed: f64| 60e6 / us as f64 * speed / own;
    let fits = |speed: f64| bpm(slowest, speed) >= BPM.0 && bpm(fastest, speed) <= BPM.1;
    let speed = speed.map(f64::from).unwrap_or_else(|| {
        [1.0, 0.5, 2.0, 0.25, 4.0, 1.0 / 3.0, 3.0, 2.0 / 3.0, 1.5]
            .into_iter()
            .map(|f| f * own)
            .find(|s| s.fract() == 0.0 && (1.0..=31.0).contains(s) && fits(*s))
            .unwrap_or(own)
    });
    for (tick, us) in &used {
        let bpm = bpm(*us, speed);
        if !(BPM.0..=BPM.1).contains(&bpm) {
            lost.add(Loss::Tempo, *tick);
        }
    }
    let first = bpm(used.first().map_or(500_000, |t| t.1), speed).clamp(BPM.0, BPM.1);
    let mut plan = TempoPlan {
        bpm: (first * 1e5).round() / 1e5,
        speed: speed as u32,
        cells: Vec::new(),
    };
    if used.len() < 2 {
        return plan;
    }
    // A row lasts this long at a tempo of one.
    let row_seconds = 60.0 / scale.rows_per_quarter as f64 * speed / own;
    let mut now = 0.0f64;
    let (mut drift, mut start) = (0.0f64, scale.seconds(map, 0));
    for row in 0..rows {
        let next = scale.seconds(map, row + 1);
        let lasts = (next - start).max(1e-9);
        start = next;
        let wanted = (row_seconds / lasts).clamp(BPM.0, BPM.1);
        // One that cannot be reached is no drift to make up for.
        let lasts = row_seconds / wanted;
        let after = |bpm: f64| drift + row_seconds / bpm - lasts;
        let limit = MOST_DRIFT.min(0.5 * lasts);
        if (now - wanted).abs() >= 1.0 || after(now).abs() > limit {
            let mut best = wanted.round();
            // The whole number on the side that takes the drift back.
            if drift > 0.5 * limit {
                best = wanted.ceil();
            } else if drift < -0.5 * limit {
                best = wanted.floor();
            }
            let best = best.clamp(BPM.0, BPM.1);
            if best != now {
                now = best;
                plan.cells.push((row, now as u8));
            }
        }
        drift = after(now);
    }
    if plan.cells.len() < 2 {
        // Nothing changes in the end.
        plan.cells.clear();
    }
    plan
}
