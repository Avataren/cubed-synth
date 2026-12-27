//! Where the places of a song are in time: [`SongTimes`].
//!
//! A place is a position of the order list and a tick in the pattern there (240 a row), a time
//! is in seconds from the song's start when it is played from there without loops: what the
//! sequencer ([`NativePlayer`]) does with it, tempo and speed effects, jumps, breaks, pattern
//! loops and pattern delays included. A song in which none of those is found is not walked: its
//! rows are all as long.
//!
//! * A row that is played again by an `E6x` has the time of its first round.
//! * While a row is held by an `EEx`, the ticks stand at its end, as they do for the notes of
//!   clips: that time belongs to the place that is played next.
//! * What is never played (the rows after a break, the patterns a jump leaves out) has the time
//!   of the next place in the order list that is.
//! * A song that jumps back to what it has played ends there.

use super::model::{NativeSong, MAX_PATTERN_ROWS, MIN_PATTERN_ROWS};
use super::player::{NativeObserver, NativeOptions, NativePlayer, RowInfo};
use super::program::{NativeProgram, MAX_TRACKS};
use super::{ParsedEffect, TICKS_PER_ROW};
use crate::profile::{EffectType, ExtSub};

/// The most rows a walk plays: all rows of the longest order list, twice. A song may go round
/// for ever in ways that never come to the same row in the same state.
const MAX_ROWS: usize = 2 * 4096 * MAX_PATTERN_ROWS as usize;
/// The most often a row is played by loops within its pattern.
const MAX_ROUNDS: u8 = 200;

/// Rows of one place of the order list that follow each other and are as long.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TimeSpan {
    /// Seconds.
    pub time: f64,
    pub sec_per_row: f64,
    /// How long the last of them is held after its end.
    pub held: f64,
    pub order: u16,
    pub row: u16,
    pub rows: u16,
}

type Span = TimeSpan;

impl TimeSpan {
    fn end(&self) -> f64 {
        self.time + self.rows as f64 * self.sec_per_row + self.held
    }

    fn has(&self, row: u32) -> bool {
        (self.row as u32..self.row as u32 + self.rows as u32).contains(&row)
    }
}

/// The times of a song's places. See the module docs.
#[derive(Clone, Debug, PartialEq)]
pub struct SongTimes {
    /// In time.
    spans: Vec<Span>,
    /// The same by order and row; of those that play the same rows again, the first round is
    /// first.
    by_place: Vec<u32>,
    /// The song's ticks before each place of the order list, and at the end of the last.
    starts: Vec<u64>,
    end: f64,
}

/// Whether a pattern has a cell that changes how long rows last or which comes next.
fn moves_time(pattern: &super::NativePattern) -> bool {
    let entries = pattern
        .tracks
        .iter()
        .take(MAX_TRACKS)
        .flat_map(|t| &t.entries);
    entries
        .filter(|e| e.macro_.is_some() || e.macro2.is_some() || !e.extras.is_empty())
        .flat_map(|e| e.cell().columns)
        .flatten()
        .any(|column| match column {
            ParsedEffect::Macro { .. } => false,
            ParsedEffect::Speed(_) | ParsedEffect::Tempo(_) => true,
            ParsedEffect::Effect(e) => {
                matches!(
                    e.kind,
                    EffectType::PosJump | EffectType::PatBreak | EffectType::PatDelay
                ) || matches!(e.sub, Some(ExtSub::PatLoop | ExtSub::PatDelay))
            }
        })
}

fn rows_of(pattern: &super::NativePattern) -> u32 {
    pattern.rows.clamp(MIN_PATTERN_ROWS, MAX_PATTERN_ROWS)
}

/// Collects what the sequencer says of the rows.
#[derive(Default)]
struct Walk {
    spans: Vec<Span>,
    /// The row that was just started.
    now: Option<RowInfo>,
}

impl NativeObserver for Walk {
    fn row(&mut self, info: &RowInfo) {
        self.now = Some(*info);
    }
}

impl Walk {
    fn push(&mut self, at: &RowInfo) {
        if let Some(last) = self.spans.last_mut() {
            if at.repeat {
                last.held += at.sec_per_row;
                return;
            }
            let follows = last.order as usize == at.order
                && (last.row + last.rows) as usize == at.row
                && last.sec_per_row == at.sec_per_row
                && last.held == 0.0;
            if follows {
                last.rows += 1;
                return;
            }
        }
        self.spans.push(Span {
            time: at.time,
            sec_per_row: at.sec_per_row,
            held: 0.0,
            order: at.order as u16,
            row: at.row as u16,
            rows: 1,
        });
    }

    /// Plays the song once. Returns the time of its end.
    fn run(&mut self, program: NativeProgram) -> f64 {
        let rows = |order| {
            let pattern = program.pattern_at(order).unwrap_or(0);
            program.pattern_rows(pattern).unwrap_or(1)
        };
        let mut starts = vec![0usize];
        for order in 0..program.order_count() {
            starts.push(starts[order] + rows(order));
        }
        let mut rounds = vec![0u8; starts[starts.len() - 1]];
        let options = NativeOptions {
            looped: false,
            ..NativeOptions::default()
        };
        let mut player = NativePlayer::new(program, 48_000.0, options);
        player.play(0);
        let mut order = 0;
        for _ in 0..MAX_ROWS {
            let looping = player.in_pattern_loop();
            if let Some(end) = player.next_row(self) {
                return end;
            }
            let Some(at) = self.now.take() else { break };
            if !at.repeat {
                let been = &mut rounds[starts[at.order] + at.row];
                let back = *been > 0 && (!looping || at.order != order);
                if back || *been >= MAX_ROUNDS {
                    return at.time;
                }
                *been += 1;
            }
            order = at.order;
            self.push(&at);
        }
        self.spans.last().map_or(0.0, Span::end)
    }
}

impl SongTimes {
    pub fn new(song: &NativeSong) -> SongTimes {
        let orders: Vec<usize> = song
            .sequence
            .iter()
            .filter_map(|id| song.pattern_index(id))
            .collect();
        let mut starts = Vec::with_capacity(orders.len() + 1);
        starts.push(0u64);
        for &p in &orders {
            let ticks = rows_of(&song.patterns[p]) * TICKS_PER_ROW;
            starts.push(starts[starts.len() - 1] + ticks as u64);
        }

        let mut played = vec![false; song.patterns.len()];
        orders.iter().for_each(|&p| played[p] = true);
        let steady = !played
            .iter()
            .zip(&song.patterns)
            .any(|(played, p)| *played && moves_time(p));
        let program = (!steady).then(|| NativeProgram::build(song).ok()).flatten();
        let (spans, end) = match program {
            Some(program) => {
                let mut walk = Walk::default();
                let end = walk.run(program);
                (walk.spans, end)
            }
            None => steady_spans(song, &orders),
        };

        SongTimes::from_parts(spans, starts, end)
    }

    /// What it is made of, for a wire: the rows in time; the song's ticks before each place of
    /// the order list and at its end; and the song's end in seconds.
    pub fn parts(&self) -> (&[TimeSpan], &[u64], f64) {
        (&self.spans, &self.starts, self.end)
    }

    /// Of its [`parts`](Self::parts).
    pub fn from_parts(spans: Vec<TimeSpan>, mut starts: Vec<u64>, end: f64) -> SongTimes {
        let mut by_place: Vec<u32> = (0..spans.len() as u32).collect();
        by_place.sort_by_key(|&i| (spans[i as usize].order, spans[i as usize].row));
        if starts.is_empty() {
            starts.push(0);
        }
        // (Whatever was sent, no pattern is shorter than nothing.)
        let mut most = 0;
        for start in &mut starts {
            most = most.max(*start);
            *start = most;
        }
        SongTimes {
            spans,
            by_place,
            starts,
            end,
        }
    }

    /// Places of the order list.
    pub fn orders(&self) -> usize {
        self.starts.len() - 1
    }

    /// The length of the pattern at a place of the order list, in ticks (0 past its end).
    pub fn ticks_at(&self, order: u16) -> u32 {
        let at = order as usize;
        match (self.starts.get(at), self.starts.get(at + 1)) {
            (Some(from), Some(to)) => (to - from) as u32,
            _ => 0,
        }
    }

    /// The first round of the row a place is in.
    fn span_of(&self, order: u16, tick: u32) -> Option<&Span> {
        let row = tick / TICKS_PER_ROW;
        let from = self
            .by_place
            .partition_point(|&i| self.spans[i as usize].order < order);
        self.by_place[from..]
            .iter()
            .take_while(|&&i| self.spans[i as usize].order == order)
            .filter(|&&i| self.spans[i as usize].has(row))
            .min()
            .map(|&i| &self.spans[i as usize])
    }

    /// Whether the song gets to a place when it is played: it exists, and no jump or break
    /// leaves it out. (A clip that starts at one it does not get to is not heard.)
    pub fn is_played(&self, order: u16, tick: u32) -> bool {
        tick < self.ticks_at(order) && self.span_of(order, tick).is_some()
    }

    /// When a place is played, in seconds. A tick past the end of its pattern is the end.
    pub fn seconds(&self, order: u16, tick: u32) -> f64 {
        if tick < self.ticks_at(order) {
            if let Some(span) = self.span_of(order, tick) {
                let rows = tick as f64 / TICKS_PER_ROW as f64 - span.row as f64;
                return span.time + rows * span.sec_per_row;
            }
        }
        // The next one in the list that is played.
        let row = tick / TICKS_PER_ROW;
        let past = tick >= self.ticks_at(order);
        let next = self.by_place.partition_point(|&i| {
            let span = &self.spans[i as usize];
            span.order < order || (span.order == order && (past || span.row as u32 <= row))
        });
        match self.by_place.get(next) {
            Some(&i) => self.spans[i as usize].time,
            None => self.end,
        }
    }

    /// What is played at a time, a tick with its fraction. Before the start it is the first
    /// place, after the end the end of the last pattern that is played.
    pub fn place(&self, seconds: f64) -> (u16, f64) {
        let whole = TICKS_PER_ROW as f64;
        let after = self.spans.partition_point(|s| s.time <= seconds);
        let Some(span) = self.spans.get(after.max(1) - 1) else {
            return (0, 0.0);
        };
        let rows = ((seconds - span.time) / span.sec_per_row).max(0.0);
        if rows >= span.rows as f64 {
            // Held, or a rounding error past the last row: the next place begins.
            if let Some(next) = self.spans.get(after) {
                return (next.order, next.row as f64 * whole);
            }
        }
        let rows = rows.min(span.rows as f64) + span.row as f64;
        (span.order, rows * whole)
    }

    /// The whole tick nearest to a time: where something that begins then is put. What is no
    /// tick of a played row any more (the end of a pattern, the row after a break) is the start
    /// of what is played next.
    pub fn nearest(&self, seconds: f64) -> (u16, u32) {
        let (order, tick) = self.place(seconds);
        let tick = tick.round() as u32;
        let after = self.spans.partition_point(|s| s.time <= seconds);
        let Some(span) = self.spans.get(after.max(1) - 1) else {
            return (0, 0);
        };
        let ends = span.order == order && tick >= (span.row + span.rows) as u32 * TICKS_PER_ROW;
        match self.spans.get(after) {
            Some(next) if ends => (next.order, next.row as u32 * TICKS_PER_ROW),
            _ => (order, tick),
        }
    }

    /// The first tick that is played at a time or after it: where something is put that must not
    /// begin earlier. None at the end of the song and after it.
    pub fn first_from(&self, seconds: f64) -> Option<(u16, u32)> {
        // (A hundred thousandth of a tick, so that a tick's own time gives the tick.)
        const NEARLY: f64 = 1e-5;
        if seconds >= self.end {
            return None;
        }
        // In a further round of a loop a row's own time is that of the first: it is over.
        let comes = |span: &Span, row: u32, tick: u32| {
            let place = (span.order, (span.row as u32 + row) * TICKS_PER_ROW + tick);
            let late = NEARLY * span.sec_per_row / TICKS_PER_ROW as f64;
            (self.seconds(place.0, place.1) >= seconds - 2.0 * late).then_some(place)
        };
        let now = self.spans.partition_point(|s| s.time <= seconds).max(1) - 1;
        for (i, span) in self.spans.iter().enumerate().skip(now) {
            let mut first = 0;
            if i == now {
                let rows = ((seconds - span.time) / span.sec_per_row).max(0.0);
                let ticks = (rows * TICKS_PER_ROW as f64 - NEARLY).ceil().max(0.0) as u32;
                let row = ticks / TICKS_PER_ROW;
                if row < span.rows as u32 {
                    if let Some(place) = comes(span, row, ticks % TICKS_PER_ROW) {
                        return Some(place);
                    }
                }
                first = row + 1;
            }
            if let Some(place) = (first..span.rows as u32).find_map(|row| comes(span, row, 0)) {
                return Some(place);
            }
        }
        None
    }

    /// When the song ends, in seconds.
    pub fn end(&self) -> f64 {
        self.end
    }

    /// The ticks of the whole song before a place: the patterns laid side by side in the order
    /// of the list, as a view of the song shows them, whatever is played of them. A tick past
    /// the end of its pattern is the end.
    pub fn song_tick(&self, order: u16, tick: u32) -> u64 {
        match self.starts.get(order as usize) {
            Some(start) => start + tick.min(self.ticks_at(order)) as u64,
            None => self.ticks(),
        }
    }

    /// The place of a tick of the whole song; past the end it is the end of the last pattern.
    pub fn at_song_tick(&self, tick: u64) -> (u16, u32) {
        let order = self.starts.partition_point(|&s| s <= tick).max(1) - 1;
        if order >= self.orders() {
            let last = self.orders().saturating_sub(1) as u16;
            return (last, self.ticks_at(last));
        }
        (order as u16, (tick - self.starts[order]) as u32)
    }

    /// The ticks of the whole song.
    pub fn ticks(&self) -> u64 {
        self.starts[self.starts.len() - 1]
    }

    /// How many ticks of the whole song something covers that starts at a place and lasts
    /// `seconds`, as a view of the song shows it. Where the song goes back meanwhile, and past
    /// its end, what follows counts as long as the row it starts on.
    pub fn ticks_of(&self, order: u16, tick: u32, seconds: f64) -> u64 {
        let from = self.seconds(order, tick);
        let start = self.song_tick(order, tick);
        let row = self
            .span_of(order, tick)
            .or(self.spans.last())
            .map_or(1.0, |s| s.sec_per_row);
        let ticks = |seconds: f64| (seconds / row * TICKS_PER_ROW as f64).round().max(1.0) as u64;
        if !self.is_played(order, tick) {
            return ticks(seconds);
        }
        let within = (self.end - from).clamp(0.0, seconds);
        let (order, tick) = self.place(from + within);
        let to = self.song_tick(order, tick.round() as u32);
        if to <= start && within > 0.0 {
            return ticks(seconds);
        }
        let past = seconds - within;
        to.saturating_sub(start) + if past > 0.0 { ticks(past) } else { 0 }
    }
}

/// The spans of a song whose rows are all as long, and its end.
fn steady_spans(song: &NativeSong, orders: &[usize]) -> (Vec<Span>, f64) {
    let bpm = song.bpm.as_f64().filter(|b| b.is_finite()).unwrap_or(120.0);
    let speed = song.initial_speed.clamp(1, 31);
    // (The sequencer's arithmetic, in its order.)
    let sec_per_row = (60_000.0 / bpm.clamp(32.0, 255.0)) / 4.0 * (speed as f64 / 6.0) / 1000.0;
    let mut time = 0.0;
    let mut spans = Vec::with_capacity(orders.len());
    for (order, &p) in orders.iter().enumerate() {
        let rows = rows_of(&song.patterns[p]);
        spans.push(Span {
            time,
            sec_per_row,
            held: 0.0,
            order: order as u16,
            row: 0,
            rows: rows as u16,
        });
        time += rows as f64 * sec_per_row;
    }
    (spans, time)
}
