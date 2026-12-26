//! The step builder: a native song's patterns as the steps a player walks.
//!
//! A port of the DAW's `playback-song-builder.ts` (`buildPlaybackStepsForTrack`)
//! plus the engine's tone-portamento target pass (`engine.ts:483`
//! `precomputeTonePortaTargets`). [`NativeProgram::build`] parses every cell
//! of a [`NativeSong`] once and turns each track of each pattern into a row
//! of optional [`NStep`]s; [`NativeProgram::set_cell`] changes one cell and
//! rebuilds exactly the track it sits in, without allocating, so a running
//! song can take an edit on the audio thread.
//!
//! The rules of one track of one pattern (the DAW's `TrackPlaybackContext`
//! is `{ instrument, last_midi }`, fresh for each pattern and track):
//!
//! 1. The instrument is the row's own, or the last one a *step* of this
//!    track in this pattern had (sticky within the pattern; the player keeps
//!    a latch across patterns).
//! 2. A row's last entry wins; rows at or past the pattern's length never play.
//! 3. Of two effect columns, column 1's effect wins; column 2's macro wins;
//!    the first speed and the first tempo (column 1, then 2) are taken.
//! 4. With no macro on the row, the track's first interpolation range that
//!    starts on it (else the first that ends on it) supplies one.
//! 5. A row builds a step only if it has a note or note-off, a volume, a
//!    macro, a speed or tempo, or an effect: a row with only an instrument
//!    builds none (and does not make the instrument sticky).
//! 6. A note-off steps with the last note of the track in this pattern.
//! 7. A step's velocity is its volume cell; else 255 when it has a note and
//!    an instrument column; else none (the running volume stays).
//! 8. A macro step carries a ramp when the row starts a range of the same
//!    macro that ends later.

mod ticks;

pub use ticks::{PatternTicks, TICKS_PER_BEAT};

use super::cell::{NativeCell, NativeNote, ParsedEffect};
use super::model::{InterpKind, NativePattern, NativeSong, MAX_PATTERN_ROWS, MIN_PATTERN_ROWS};
use crate::profile::{Effect, EffectType};

/// The most tracks a program plays (a pattern's tracks past it are ignored).
pub const MAX_TRACKS: usize = 32;

/// The most cells (rows x tracks, summed over every pattern) a program holds.
/// Each costs a parsed cell and a step (about 150 bytes); a bigger song is
/// refused when it is built.
pub const MAX_CELLS: usize = 4 * 1024 * 1024;

/// How a macro ramp runs.
pub type RampKind = InterpKind;

/// A macro ramp from the row it starts on to `target_row`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MacroRamp {
    pub target_row: u32,
    pub target_value: f64,
    pub kind: RampKind,
}

/// A macro set by a step: macro `index` (0..=3) to `value` (0..=1).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MacroStep {
    pub index: u8,
    pub value: f64,
    pub ramp: Option<MacroRamp>,
}

/// One row of one track, built: the DAW's `PlaybackStep`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NStep {
    /// The instrument the step plays: the row's own, or the sticky one of the
    /// pattern. `Some(0)` is an id no slot has; `None` is none yet.
    pub instrument: Option<u8>,
    /// The note, or for a note-off the last note of this track in this
    /// pattern (none when there was none).
    pub midi: Option<i32>,
    /// A tone portamento row with no note of its own aims at the last note
    /// the track stated, which may be in an earlier pattern. The DAW writes it
    /// into `midi`; it is kept apart here so an edit can clear it (the pass
    /// that fills it runs again after every [`NativeProgram::set_cell`]).
    pub tp_midi: Option<i32>,
    pub note_off: bool,
    /// 0..=255: the volume cell, or 255 for a note with an instrument column.
    pub velocity: Option<u8>,
    /// The first macro-0 value of either column (0..=1). The synth ignores it.
    pub pan: Option<f64>,
    pub effect: Option<Effect>,
    /// `F01`-`F1F` (and `F00` as 0).
    pub speed: Option<u8>,
    /// `F20`-`FFF`.
    pub tempo: Option<u8>,
    pub macro_cmd: Option<MacroStep>,
}

impl NStep {
    /// The note the step plays or aims at: its own, else the tone portamento
    /// target carried in from an earlier row.
    pub fn target_midi(&self) -> Option<i32> {
        self.midi.or(self.tp_midi)
    }
}

/// A macro ramp range of a track, as the step builder reads it (integer rows,
/// a macro 0..=3: a range the file spells otherwise never matches a row).
#[derive(Clone, Copy, Debug, PartialEq)]
struct Range {
    start: u32,
    end: u32,
    index: u8,
    start_value: f64,
    end_value: f64,
    kind: RampKind,
}

impl Range {
    fn of(r: &super::model::Interpolation) -> Option<Range> {
        Some(Range {
            start: r.start_row_index()?,
            end: r.end_row_index()?,
            index: r.macro_slot()?,
            start_value: r.start_f64(),
            end_value: r.end_f64(),
            kind: r.kind(),
        })
    }

    /// `interpolateValue`: equal rows give the end value.
    fn value_at(&self, row: u32) -> f64 {
        if self.end == self.start {
            return self.end_value;
        }
        let t = (row as f64 - self.start as f64) / (self.end as f64 - self.start as f64);
        self.start_value + (self.end_value - self.start_value) * t
    }
}

/// What a pattern's steps say that a player starting part-way needs without
/// scanning them: refreshed by every edit.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PatternSummary {
    /// The last step with a speed command in row order, tracks ascending
    /// within a row: `(row, track, speed)`.
    pub last_speed: Option<(u32, u8, u8)>,
    /// The same for tempo.
    pub last_tempo: Option<(u32, u8, u8)>,
    /// Per track: the row and instrument of the last step that had one.
    pub track_instrument: Vec<Option<(u32, u8)>>,
    /// How long it is.
    pub ticks: PatternTicks,
}

#[derive(Clone, Debug, PartialEq)]
struct ProgPattern {
    /// Its id as a number: what stays the same when patterns are added, moved or removed.
    key: u64,
    rows: usize,
    tracks: usize,
    /// rows x tracks, row-major.
    cells: Vec<NativeCell>,
    steps: Vec<Option<NStep>>,
    /// Per track.
    ranges: Vec<Vec<Range>>,
    summary: PatternSummary,
}

/// A track's running state while its rows are built.
#[derive(Default)]
struct Context {
    instrument: Option<u8>,
    last_midi: Option<i32>,
}

/// A song ready to play: its patterns as steps, its order list and its
/// start tempo.
#[derive(Clone, Debug, PartialEq)]
pub struct NativeProgram {
    tracks: usize,
    /// The pattern (index into `patterns`) at each order position.
    order: Vec<usize>,
    patterns: Vec<ProgPattern>,
    bpm: f64,
    speed: u32,
}

/// A pattern's id as a number (FNV-1a), the same in every program built of the song.
pub fn pattern_key(id: &str) -> u64 {
    id.bytes().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ byte as u64).wrapping_mul(0x0100_0000_01b3)
    })
}

fn pattern_rows(p: &NativePattern, default_rows: u32) -> usize {
    let rows = if p.rows == 0 { default_rows } else { p.rows };
    rows.clamp(MIN_PATTERN_ROWS, MAX_PATTERN_ROWS) as usize
}

impl ProgPattern {
    fn build(p: &NativePattern, default_rows: u32) -> ProgPattern {
        let rows = pattern_rows(p, default_rows);
        let tracks = p.tracks.len().min(MAX_TRACKS);
        let mut pattern = ProgPattern {
            key: pattern_key(&p.id),
            rows,
            tracks,
            cells: vec![NativeCell::default(); rows * tracks],
            steps: vec![None; rows * tracks],
            ranges: Vec::with_capacity(tracks),
            summary: PatternSummary {
                track_instrument: vec![None; tracks],
                ..PatternSummary::default()
            },
        };
        for (t, track) in p.tracks.iter().take(tracks).enumerate() {
            // The last entry of a row wins; rows outside the pattern never play.
            for entry in &track.entries {
                if let Some(row) = entry.row_index().map(|r| r as usize).filter(|&r| r < rows) {
                    pattern.cells[row * tracks + t] = entry.cell();
                }
            }
            pattern.ranges.push(
                track
                    .interpolations
                    .iter()
                    .flatten()
                    .filter_map(Range::of)
                    .collect(),
            );
            pattern.rebuild_track(t);
        }
        pattern.refresh_summary();
        pattern
    }

    /// Builds every step of one track from its cells and ranges. Allocates
    /// nothing.
    fn rebuild_track(&mut self, t: usize) {
        let ProgPattern {
            rows,
            tracks,
            cells,
            steps,
            ranges,
            ..
        } = self;
        let mut ctx = Context::default();
        for row in 0..*rows {
            let at = row * *tracks + t;
            steps[at] = build_step(&cells[at], &ranges[t], row as u32, &mut ctx);
        }
    }

    fn refresh_summary(&mut self) {
        let mut summary = std::mem::take(&mut self.summary);
        summary.last_speed = None;
        summary.last_tempo = None;
        summary.track_instrument.iter_mut().for_each(|s| *s = None);
        for row in 0..self.rows {
            for t in 0..self.tracks {
                let Some(step) = &self.steps[row * self.tracks + t] else {
                    continue;
                };
                if let Some(v) = step.speed {
                    summary.last_speed = Some((row as u32, t as u8, v));
                }
                if let Some(v) = step.tempo {
                    summary.last_tempo = Some((row as u32, t as u8, v));
                }
                if let Some(i) = step.instrument {
                    summary.track_instrument[t] = Some((row as u32, i));
                }
            }
        }
        summary.ticks = self.count_ticks();
        self.summary = summary;
    }
}

/// One row of one track: the DAW's loop body, rule for rule.
fn build_step(cell: &NativeCell, ranges: &[Range], row: u32, ctx: &mut Context) -> Option<NStep> {
    let instrument = cell.instrument.map(|i| i as u8).or(ctx.instrument);
    let (midi, note_off) = match cell.note {
        NativeNote::None => (None, false),
        NativeNote::Off => (None, true),
        NativeNote::On(m) => (Some(m), false),
    };
    let [col1, col2] = cell.columns;

    // The track's first range that starts here, and its first that ends here.
    let mut start: Option<&Range> = None;
    let mut end: Option<&Range> = None;
    for r in ranges.iter().filter(|r| r.start <= row && row <= r.end) {
        if start.is_none() && r.start == row {
            start = Some(r);
        }
        if end.is_none() && r.end == row && r.start != row {
            end = Some(r);
        }
    }

    // Column 2's macro wins, column 1's effect wins.
    let macro_of = |c: &Option<ParsedEffect>| match c {
        Some(ParsedEffect::Macro { index, value }) => Some((*index, *value)),
        _ => None,
    };
    let effect_of = |c: &Option<ParsedEffect>| match c {
        Some(ParsedEffect::Effect(e)) => Some(*e),
        _ => None,
    };
    let mut macro_value = macro_of(&col2).or_else(|| macro_of(&col1));
    let effect = effect_of(&col1).or_else(|| effect_of(&col2));
    if macro_value.is_none() {
        // Middle rows of a range synthesize nothing.
        macro_value = start.or(end).map(|r| (r.index, r.value_at(row)));
    }

    let (mut speed, mut tempo) = (None, None);
    for c in [col1, col2] {
        match c {
            Some(ParsedEffect::Speed(v)) if speed.is_none() => speed = Some(v),
            Some(ParsedEffect::Tempo(v)) if tempo.is_none() => tempo = Some(v),
            _ => {}
        }
    }

    if !(note_off
        || midi.is_some()
        || cell.volume.is_some()
        || macro_value.is_some()
        || speed.is_some()
        || tempo.is_some()
        || effect.is_some())
    {
        return None;
    }

    let mut step = NStep {
        instrument,
        midi: None,
        tp_midi: None,
        note_off,
        velocity: None,
        pan: None,
        effect,
        speed,
        tempo,
        macro_cmd: None,
    };
    if midi.is_some() {
        step.midi = midi;
        ctx.last_midi = midi;
    } else if note_off {
        step.midi = ctx.last_midi;
    }
    step.pan = [col1, col2].iter().find_map(|c| match macro_of(c) {
        Some((0, value)) => Some(value),
        _ => None,
    });
    step.velocity = match cell.volume {
        Some(v) => Some(v),
        None if midi.is_some() && cell.instrument.is_some() => Some(255),
        None => None,
    };
    if let Some((index, value)) = macro_value {
        let ramp = start
            .filter(|r| r.index == index && row < r.end)
            .map(|r| MacroRamp {
                target_row: r.end,
                target_value: r.end_value,
                kind: r.kind,
            });
        step.macro_cmd = Some(MacroStep { index, value, ramp });
    }
    if instrument.is_some() {
        ctx.instrument = instrument;
    }
    Some(step)
}

impl NativeProgram {
    /// Parses and builds a song. Fails only for a song with no pattern, or one
    /// bigger than [`MAX_CELLS`] (rows x tracks over all its patterns).
    pub fn build(song: &NativeSong) -> Result<NativeProgram, String> {
        if song.patterns.is_empty() {
            return Err("The song has no patterns".into());
        }
        let cells: usize = song
            .patterns
            .iter()
            .map(|p| pattern_rows(p, song.pattern_rows) * p.tracks.len().min(MAX_TRACKS))
            .sum();
        if cells > MAX_CELLS {
            return Err(format!(
                "The song is too big to play: its patterns hold {cells} cells and the limit is {MAX_CELLS}"
            ));
        }
        let patterns: Vec<ProgPattern> = song
            .patterns
            .iter()
            .map(|p| ProgPattern::build(p, song.pattern_rows))
            .collect();

        // The order list as the DAW resolves it: ids that name no pattern are
        // dropped; if nothing is left, the current pattern, else the first.
        let mut order: Vec<usize> = song
            .sequence
            .iter()
            .filter_map(|id| song.pattern_index(id))
            .collect();
        if order.is_empty() {
            order.push(
                song.current_pattern_id
                    .as_deref()
                    .and_then(|id| song.pattern_index(id))
                    .unwrap_or(0),
            );
        }

        let mut program = NativeProgram {
            tracks: patterns.iter().map(|p| p.tracks).max().unwrap_or(0),
            order,
            patterns,
            bpm: song.bpm.as_f64().filter(|b| b.is_finite()).unwrap_or(120.0),
            speed: song.initial_speed.clamp(1, 31),
        };
        for t in 0..program.tracks {
            program.fill_tone_porta_targets(t);
        }
        Ok(program)
    }

    /// The tracks a pattern can have at most (the most of any pattern, capped
    /// at [`MAX_TRACKS`]).
    pub fn tracks(&self) -> usize {
        self.tracks
    }

    pub fn order_count(&self) -> usize {
        self.order.len()
    }

    /// The pattern (an index) at an order position.
    pub fn pattern_at(&self, order: usize) -> Option<usize> {
        self.order.get(order).copied()
    }

    pub fn pattern_count(&self) -> usize {
        self.patterns.len()
    }

    pub fn pattern_rows(&self, pattern: usize) -> Option<usize> {
        self.patterns.get(pattern).map(|p| p.rows)
    }

    /// The pattern's [`pattern_key`]: which one it is in another program of the same song.
    pub fn pattern_key(&self, pattern: usize) -> Option<u64> {
        self.patterns.get(pattern).map(|p| p.key)
    }

    /// The pattern that has a [`pattern_key`].
    pub fn pattern_of(&self, key: u64) -> Option<usize> {
        self.patterns.iter().position(|p| p.key == key)
    }

    fn key_at(&self, order: usize) -> Option<u64> {
        self.pattern_key(self.pattern_at(order)?)
    }

    /// Where a position of this program's order list is in the list of another: what is
    /// before and after the change stays with its neighbours; in the changed part it goes to
    /// the nearest place that plays the same pattern, else stays where it is by number.
    pub fn order_in(&self, order: usize, other: &NativeProgram) -> usize {
        let (from, to) = (self.order.len(), other.order.len());
        let last = to.saturating_sub(1);
        let same = |a: usize, b: usize| self.key_at(a) == other.key_at(b);
        let short = from.min(to);
        let before = (0..short).take_while(|&i| same(i, i)).count();
        if order < before {
            return order;
        }
        let after = (0..short - before)
            .take_while(|&i| same(from - 1 - i, to - 1 - i))
            .count();
        if order + after >= from {
            return (order + to).saturating_sub(from).min(last);
        }
        let key = self.key_at(order);
        (0..to)
            .filter(|&i| key.is_some() && other.key_at(i) == key)
            .min_by_key(|i| i.abs_diff(order))
            .unwrap_or(order.min(last))
    }

    /// How many tracks a pattern has (up to [`MAX_TRACKS`]).
    pub fn pattern_tracks(&self, pattern: usize) -> Option<usize> {
        self.patterns.get(pattern).map(|p| p.tracks)
    }

    /// The song's start tempo, beats per minute, as the file has it (the
    /// player holds it to 32..=255).
    pub fn bpm(&self) -> f64 {
        self.bpm
    }

    /// The song's start speed, ticks per row (1..=31).
    pub fn speed(&self) -> u32 {
        self.speed
    }

    /// The step of a track on a row, if the row built one.
    pub fn step(&self, pattern: usize, row: usize, track: usize) -> Option<&NStep> {
        let p = self.patterns.get(pattern)?;
        if row >= p.rows || track >= p.tracks {
            return None;
        }
        p.steps[row * p.tracks + track].as_ref()
    }

    /// The parsed cell of a track on a row.
    pub fn cell(&self, pattern: usize, row: usize, track: usize) -> Option<&NativeCell> {
        let p = self.patterns.get(pattern)?;
        if row >= p.rows || track >= p.tracks {
            return None;
        }
        Some(&p.cells[row * p.tracks + track])
    }

    pub fn summary(&self, pattern: usize) -> Option<&PatternSummary> {
        self.patterns.get(pattern).map(|p| &p.summary)
    }

    /// Cells held (rows x tracks over all patterns): what a rebuild costs.
    pub fn cell_count(&self) -> usize {
        self.patterns.iter().map(|p| p.rows * p.tracks).sum()
    }

    /// Rows walked by the tone-portamento pass of one track after an edit
    /// (every row of every order position): what a live [`set_cell`] costs
    /// besides the edited track's own rows. A host with a hard real-time
    /// budget can refuse a live edit above its own limit and rebuild instead.
    ///
    /// [`set_cell`]: NativeProgram::set_cell
    pub fn order_rows(&self) -> usize {
        self.order.iter().map(|&p| self.patterns[p].rows).sum()
    }

    /// Replaces one cell and rebuilds what it affects: the track's steps in
    /// that pattern, that pattern's summary, and the tone-portamento targets
    /// of that track in every pattern (a target can come from a note in an
    /// earlier pattern). Allocates nothing. `false` when the pattern, track or
    /// row is outside the program (nothing changes).
    ///
    /// Afterwards the program equals the one [`build`] would make of the
    /// song with the same edit.
    ///
    /// [`build`]: NativeProgram::build
    pub fn set_cell(&mut self, pattern: usize, track: usize, row: usize, cell: NativeCell) -> bool {
        let Some(p) = self.patterns.get_mut(pattern) else {
            return false;
        };
        if track >= p.tracks || row >= p.rows {
            return false;
        }
        let at = row * p.tracks + track;
        if p.cells[at] == cell {
            return true;
        }
        p.cells[at] = cell;
        p.rebuild_track(track);
        p.refresh_summary();
        self.fill_tone_porta_targets(track);
        true
    }

    /// The engine's `precomputeTonePortaTargets` for one track: walking the
    /// order list, a tone portamento row (3xx, 5xy) with no note of its own
    /// aims at the last note the track stated ("a plain note *arrives*, so it
    /// is the channel's target from then on"), even from an earlier pattern.
    ///
    /// The DAW writes the target into the shared step, so a pattern that
    /// appears twice keeps what its first visit filled and, on the second,
    /// takes it as a note the row stated. `tp_midi` is that field: a step
    /// that already holds one counts as stating it. The pass clears the track's
    /// targets first, so it gives the same result run again on any state.
    fn fill_tone_porta_targets(&mut self, track: usize) {
        for &p in &self.order {
            let pattern = &mut self.patterns[p];
            if track < pattern.tracks {
                for row in 0..pattern.rows {
                    if let Some(step) = &mut pattern.steps[row * pattern.tracks + track] {
                        step.tp_midi = None;
                    }
                }
            }
        }
        let mut last: Option<i32> = None;
        for &p in &self.order {
            let pattern = &mut self.patterns[p];
            if track >= pattern.tracks {
                continue;
            }
            for row in 0..pattern.rows {
                let Some(step) = &mut pattern.steps[row * pattern.tracks + track] else {
                    continue;
                };
                if step.note_off {
                    continue;
                }
                let tone_porta = matches!(
                    step.effect,
                    Some(Effect {
                        kind: EffectType::TonePorta | EffectType::TonePortaVol,
                        ..
                    })
                );
                if let Some(stated) = step.target_midi() {
                    last = Some(stated);
                } else if tone_porta && last.is_some() {
                    step.tp_midi = last;
                }
            }
        }
    }
}
