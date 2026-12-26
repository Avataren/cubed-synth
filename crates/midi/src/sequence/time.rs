//! Ticks to seconds and back, and ticks to bars and beats.

use crate::file::{Division, DEFAULT_TEMPO, DEFAULT_TICKS_PER_QUARTER};

/// Converts between ticks and seconds under a song's tempo changes.
///
/// Every tempo's start is kept as a whole number of small units (a microsecond
/// divided by the ticks per quarter), so nothing is lost from one tempo to the
/// next: the seconds of a tick are rounded once, however long the song is and
/// however many tempo changes come before it.
#[derive(Clone, Debug, PartialEq)]
pub struct TempoMap {
    /// In tick order; the first is at tick 0.
    spans: Vec<Span>,
    units_per_second: f64,
    /// The ticks in a quarter note (half a second of them in an SMPTE file).
    quarter: u64,
}

/// The stretch from one tempo change to the next.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Span {
    tick: u64,
    /// The time at `tick`.
    units: u128,
    units_per_tick: u32,
    /// Microseconds per quarter note.
    tempo: u32,
}

impl TempoMap {
    /// The map for tempo changes given as (tick, microseconds per quarter
    /// note), in any order. The last of several at one tick counts. A tempo of
    /// 0 would stop time, so it is passed over. Before the first change the
    /// tempo is 120 bpm.
    ///
    /// With an SMPTE division a tick has a fixed length and the changes are
    /// ignored. A division that makes no sense (0 ticks) is taken for 120 ticks
    /// per quarter.
    pub fn new(division: Division, changes: &[(u64, u32)]) -> TempoMap {
        let ticks_per_quarter = match division {
            Division::Smpte {
                frames_per_second,
                ticks_per_frame,
            } if frames_per_second > 0 && ticks_per_frame > 0 => {
                return TempoMap::fixed(frames_per_second, ticks_per_frame);
            }
            Division::TicksPerQuarter(ticks) if ticks > 0 => ticks,
            _ => DEFAULT_TICKS_PER_QUARTER,
        };
        let mut sorted: Vec<(u64, u32)> = changes.iter().copied().filter(|c| c.1 > 0).collect();
        sorted.sort_by_key(|change| change.0);
        let mut spans = vec![Span {
            tick: 0,
            units: 0,
            units_per_tick: DEFAULT_TEMPO,
            tempo: DEFAULT_TEMPO,
        }];
        for (tick, tempo) in sorted {
            let last = spans[spans.len() - 1];
            if last.tick == tick {
                spans.pop();
            } else if last.tempo == tempo {
                continue;
            }
            spans.push(Span {
                tick,
                units: last.units_at(tick),
                units_per_tick: tempo,
                tempo,
            });
        }
        TempoMap {
            spans,
            units_per_second: ticks_per_quarter as f64 * 1e6,
            quarter: ticks_per_quarter as u64,
        }
    }

    /// Ticks of a fixed length: `ticks` to a frame, `frames` to the second,
    /// where 29 means 30000/1001 (NTSC's 29.97).
    fn fixed(frames: u8, ticks: u8) -> TempoMap {
        let (units_per_tick, frames) = match frames {
            29 => (1001, 30_000),
            _ => (1, frames as u32),
        };
        let units_per_second = frames as f64 * ticks as f64;
        TempoMap {
            spans: vec![Span {
                tick: 0,
                units: 0,
                units_per_tick,
                tempo: DEFAULT_TEMPO,
            }],
            units_per_second,
            quarter: ((units_per_second / units_per_tick as f64 / 2.0).round() as u64).max(1),
        }
    }

    /// When a tick is, in seconds from the start.
    pub fn seconds_at(&self, tick: u64) -> f64 {
        self.span_at(tick).units_at(tick) as f64 / self.units_per_second
    }

    /// The tick that is going on at this time: the last one that has started.
    /// `tick_at(seconds_at(t))` is `t`.
    pub fn tick_at(&self, seconds: f64) -> u64 {
        // The cast takes a negative time and NaN to 0.
        let units = (seconds * self.units_per_second) as u128;
        let after = self.spans.partition_point(|span| span.units <= units);
        let span = &self.spans[after.max(1) - 1];
        let ticks = units.saturating_sub(span.units) / span.units_per_tick as u128;
        let tick = span
            .tick
            .saturating_add(u64::try_from(ticks).unwrap_or(u64::MAX));
        // The seconds were rounded, which can put them just across a tick.
        if self.seconds_at(tick) > seconds {
            tick.saturating_sub(1)
        } else if self.seconds_at(tick.saturating_add(1)) <= seconds {
            tick.saturating_add(1)
        } else {
            tick
        }
    }

    /// How many quarter notes there are before this time, with the part of the one that is on.
    pub fn quarters_at(&self, seconds: f64) -> f64 {
        // (`max` also turns NaN into 0.)
        let units = seconds.max(0.0) * self.units_per_second;
        let after = self.spans.partition_point(|s| s.units as f64 <= units);
        let span = &self.spans[after.max(1) - 1];
        let ticks = (units - span.units as f64) / span.units_per_tick as f64;
        (span.tick as f64 + ticks) / self.quarter as f64
    }

    /// When the tempo changes next after this time, in seconds.
    pub fn next_change(&self, seconds: f64) -> Option<f64> {
        let start = |span: &Span| span.units as f64 / self.units_per_second;
        let after = self.spans.partition_point(|span| start(span) <= seconds);
        self.spans.get(after).map(start)
    }

    /// The tempo at a tick, in microseconds per quarter note.
    pub fn tempo_at(&self, tick: u64) -> u32 {
        self.span_at(tick).tempo
    }

    /// The tempo at a tick, in quarter notes per minute.
    pub fn bpm_at(&self, tick: u64) -> f64 {
        60e6 / self.tempo_at(tick) as f64
    }

    /// The ticks in a quarter note. An SMPTE file has no quarter notes; it
    /// gets half a second, which is one at 120 bpm.
    pub fn ticks_per_quarter(&self) -> u64 {
        self.quarter
    }

    fn span_at(&self, tick: u64) -> &Span {
        // The first span is at 0, so there is always one.
        &self.spans[self.spans.partition_point(|span| span.tick <= tick) - 1]
    }
}

impl Span {
    fn units_at(&self, tick: u64) -> u128 {
        self.units + (tick - self.tick) as u128 * self.units_per_tick as u128
    }
}

/// A place in a song as a musician counts it, except that all three count
/// from 0.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BarPosition {
    pub bar: u64,
    /// The beat in the bar; a beat is the time signature's denominator.
    pub beat: u32,
    /// Ticks into the beat.
    pub tick: u64,
}

/// Where a song's bars and beats are, from its time signatures.
#[derive(Clone, Debug, PartialEq)]
pub struct BarMap {
    /// In tick order; the first is at tick 0.
    meters: Vec<Meter>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Meter {
    tick: u64,
    /// The bar that starts at `tick`.
    bar: u64,
    beats: u8,
    beat_ticks: u64,
}

impl BarMap {
    /// The map for time signatures given as (tick, beats in a bar, the
    /// denominator's power of two), in any order; 4/4 before the first. A
    /// signature starts a new bar, wherever in the old one it comes.
    pub fn new(ticks_per_quarter: u64, signatures: &[(u64, u8, u8)]) -> BarMap {
        let beat_ticks = |power: u8| ((ticks_per_quarter * 4) >> power.min(6)).max(1);
        let mut sorted: Vec<_> = signatures.iter().copied().filter(|s| s.1 > 0).collect();
        sorted.sort_by_key(|signature| signature.0);
        let mut meters = vec![Meter {
            tick: 0,
            bar: 0,
            beats: 4,
            beat_ticks: beat_ticks(2),
        }];
        for (tick, beats, power) in sorted {
            let last = meters[meters.len() - 1];
            let bars = (tick - last.tick).div_ceil(last.bar_ticks());
            if last.tick == tick {
                meters.pop();
            }
            meters.push(Meter {
                tick,
                bar: last.bar + bars,
                beats,
                beat_ticks: beat_ticks(power),
            });
        }
        BarMap { meters }
    }

    /// The bar and beat a tick is in.
    pub fn position_of(&self, tick: u64) -> BarPosition {
        let meter = &self.meters[self.meters.partition_point(|m| m.tick <= tick) - 1];
        let into = tick - meter.tick;
        let in_bar = into % meter.bar_ticks();
        BarPosition {
            bar: meter.bar + into / meter.bar_ticks(),
            beat: (in_bar / meter.beat_ticks) as u32,
            tick: in_bar % meter.beat_ticks,
        }
    }

    /// The tick a beat of a bar starts at.
    pub fn tick_of(&self, bar: u64, beat: u32) -> u64 {
        let meter = &self.meters[self.meters.partition_point(|m| m.bar <= bar) - 1];
        (bar - meter.bar)
            .saturating_mul(meter.bar_ticks())
            .saturating_add(beat as u64 * meter.beat_ticks)
            .saturating_add(meter.tick)
    }

    /// The beats in a bar.
    pub fn beats_in(&self, bar: u64) -> u32 {
        self.meters[self.meters.partition_point(|m| m.bar <= bar) - 1].beats as u32
    }
}

impl Meter {
    fn bar_ticks(&self) -> u64 {
        self.beats as u64 * self.beat_ticks
    }
}
