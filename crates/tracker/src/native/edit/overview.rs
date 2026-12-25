//! Small pictures of patterns for an arrangement: what sounds on each track, in as many
//! columns as the picture has.

use serde_json::{json, Value};

use super::NativeDoc;
use crate::edit::json::Res;
use crate::native::{NativeNote, ParsedEffect, MAX_TRACKS, TICKS_PER_ROW};
use crate::profile::{EffectType, ExtSub};

/// The most columns of a picture (one a row of the longest pattern, four times).
pub const MAX_COLUMNS: usize = 1024;

/// What a pattern looks like from far away.
#[derive(Clone, Debug, PartialEq)]
pub struct Overview {
    pub tracks: usize,
    pub columns: usize,
    /// The pattern's number of [`NativeDoc::pattern_revisions`] this is a picture of.
    pub rev: u64,
    /// `tracks * columns` bytes, track by track: the low seven bits are the level of the
    /// loudest note that sounds in the column (0 is silence, 127 full), the top bit says that
    /// one starts in it.
    pub cells: Vec<u8>,
}

/// The top bit of a cell: a note starts in this column.
pub const STARTS: u8 = 0x80;

impl Overview {
    pub fn to_json(&self) -> Value {
        json!({
            "tracks": self.tracks,
            "columns": self.columns,
            "rev": self.rev,
            "cells": self.cells,
        })
    }
}

/// One track's columns while they are filled.
struct Strip<'a> {
    cells: &'a mut [u8],
    ticks: u32,
}

impl Strip<'_> {
    fn column(&self, tick: u32) -> usize {
        (tick as u64 * self.cells.len() as u64 / self.ticks as u64) as usize
    }

    /// A note from `start` to `end` (in ticks) with a velocity.
    fn note(&mut self, start: u32, end: u32, level: u8) {
        if start >= self.ticks {
            return;
        }
        let first = self.column(start);
        // The column its last tick is in.
        let last = self.column(end.clamp(start + 1, self.ticks) - 1);
        for cell in &mut self.cells[first..=last] {
            *cell = (*cell & STARTS) | (*cell & !STARTS).max(level.clamp(1, 127));
        }
        self.cells[first] |= STARTS;
    }
}

impl NativeDoc {
    /// A picture of a pattern in `columns` (1-1024) columns: clips and cells. Cells are read
    /// simply: a note lasts to the next note, key off or cut of its track and has the level
    /// of its volume column. Muted notes are not in it.
    pub fn overview(&self, pattern: usize, columns: usize) -> Res<Overview> {
        let p = self.pattern_ref(pattern)?;
        if !(1..=MAX_COLUMNS).contains(&columns) {
            return Err(format!(
                "a picture has 1 to {MAX_COLUMNS} columns, not {columns}"
            ));
        }
        let tracks = self.tracks().min(MAX_TRACKS);
        let ticks = p.rows * TICKS_PER_ROW;
        let mut cells = vec![0u8; tracks * columns];
        for (track, cells) in p.tracks.iter().zip(cells.chunks_mut(columns)) {
            let mut strip = Strip { cells, ticks };
            for n in track.clip.iter().flat_map(|c| &c.notes) {
                if !n.mute {
                    strip.note(n.tick as u32, n.end(), n.vel);
                }
            }
            if track.entries.is_empty() {
                continue;
            }
            // The last entry of a row is the cell.
            let mut by_row = vec![None; p.rows as usize];
            for e in &track.entries {
                if let Some(row) = e.row_index().filter(|r| *r < p.rows) {
                    by_row[row as usize] = Some(e);
                }
            }
            let mut open: Option<(u32, u8)> = None;
            for (row, e) in by_row.iter().enumerate() {
                let Some(e) = e else { continue };
                let cell = e.cell();
                let at = row as u32 * TICKS_PER_ROW;
                let cut = cell.columns.iter().any(|c| {
                    matches!(c, Some(ParsedEffect::Effect(x))
                        if x.kind == EffectType::NoteCut || x.sub == Some(ExtSub::NoteCut))
                });
                if cell.note != NativeNote::None {
                    if let Some((start, level)) = open.take() {
                        strip.note(start, at, level);
                    }
                }
                if let NativeNote::On(_) = cell.note {
                    let level = cell.volume.map_or(127, |v| (v as u32 * 127 / 255) as u8);
                    if level > 0 {
                        open = Some((at, level));
                    }
                }
                if cut {
                    if let Some((start, level)) = open.take() {
                        strip.note(start, at + TICKS_PER_ROW / 2, level);
                    }
                }
            }
            if let Some((start, level)) = open {
                strip.note(start, ticks, level);
            }
        }
        Ok(Overview {
            tracks,
            columns,
            rev: self.pattern_revs[pattern],
            cells,
        })
    }
}
