//! Where a row is in the song, in ticks: the song's own count of time, which knows nothing of
//! tempo. Twenty-four of them are a beat (a row of speed 6 is a sixteenth).
//!
//! It is a matter of the place alone: the ticks of every row before it, each played as often as
//! a pattern delay (`EEx`) says, a pattern up to the first row that leaves it (`Dxx`, `Bxx`). So
//! a seek, a loop that comes back and the song played from its top agree on it. The rounds of an
//! `E6x` do not count: its rows are where they were the first time.

use super::{NativeProgram, ProgPattern};
use crate::profile::{EffectType, ExtSub};

/// Ticks of a beat (a quarter note), at any speed and tempo.
pub const TICKS_PER_BEAT: u32 = 24;

/// How long a pattern lasts, played once through.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PatternTicks {
    /// The rows that are played at the speed the pattern is entered with.
    lead: u32,
    /// The ticks of the rows from its first speed command on.
    rest: u32,
    /// The speed it is left with, if it sets one.
    speed: Option<u8>,
    /// The row a `Dxx` enters the next pattern on.
    enters: u16,
}

/// What a row says about time.
struct RowTicks {
    speed: Option<u8>,
    /// How often it is played.
    times: u32,
    /// It leaves the pattern, for this row of the next.
    leaves: Option<u16>,
}

impl ProgPattern {
    fn row_ticks(&self, row: usize) -> RowTicks {
        let (mut speed, mut held) = (None, 0);
        let (mut jumps, mut breaks) = (false, None);
        for step in self.steps[row * self.tracks..][..self.tracks]
            .iter()
            .flatten()
        {
            speed = step.speed.or(speed);
            let Some(effect) = step.effect else { continue };
            match (effect.kind, effect.sub) {
                (EffectType::PosJump, _) => jumps = true,
                (EffectType::PatBreak, _) => {
                    breaks = Some(effect.x as u16 * 10 + effect.y as u16 + (held > 0) as u16);
                }
                (EffectType::ExtEffect, Some(ExtSub::PatLoop)) => {}
                (EffectType::PatDelay, _) if held == 0 => held = effect.y as u32,
                _ => {}
            }
        }
        RowTicks {
            speed: speed.map(|s| s.max(1)),
            times: 1 + held,
            leaves: if jumps { Some(0) } else { breaks },
        }
    }

    pub(super) fn count_ticks(&self) -> PatternTicks {
        let mut ticks = PatternTicks::default();
        for row in 0..self.rows {
            let at = self.row_ticks(row);
            ticks.speed = at.speed.or(ticks.speed);
            match ticks.speed {
                Some(speed) => ticks.rest += speed as u32 * at.times,
                None => ticks.lead += at.times,
            }
            if let Some(enters) = at.leaves {
                ticks.enters = enters;
                break;
            }
        }
        ticks
    }

    /// The ticks of the rows before `row`, entered with `speed`.
    fn ticks_before(&self, row: usize, mut speed: u32) -> u64 {
        (0..row.min(self.rows)).fold(0, |ticks, row| {
            let at = self.row_ticks(row);
            speed = at.speed.map_or(speed, u32::from);
            ticks + speed as u64 * at.times as u64
        })
    }
}

impl NativeProgram {
    /// The ticks from the start of the song to a row of an order position. Walks the order list
    /// up to there and that pattern's rows. Allocates nothing.
    pub fn ticks_to(&self, order: usize, row: usize) -> u64 {
        let mut speed = self.speed.clamp(1, 255);
        let (mut ticks, mut enters) = (0u64, 0usize);
        for (at, &pattern) in self.order.iter().enumerate().take(order.saturating_add(1)) {
            let pattern = &self.patterns[pattern];
            if enters > 0 {
                // The rows a break has left out were not played.
                let row = enters.min(pattern.rows - 1);
                ticks = ticks.saturating_sub(pattern.ticks_before(row, speed));
            }
            if at == order {
                return ticks + pattern.ticks_before(row, speed);
            }
            let whole = pattern.summary.ticks;
            ticks += whole.lead as u64 * speed as u64 + whole.rest as u64;
            speed = whole.speed.map_or(speed, u32::from);
            enters = whole.enters as usize;
        }
        ticks
    }
}
