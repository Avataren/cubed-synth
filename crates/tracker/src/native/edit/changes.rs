//! What an edit touched ([`Changes`]) and what a playing song can take of it
//! without being built again ([`LiveEdit`]).

use std::collections::BTreeMap;

use cubed_dsp::live::ParamEdit;
use serde_json::{json, Value};

use crate::native::LiveCell;

/// How many changed cells a [`Changes`] lists.
pub const MAX_CELLS: usize = 1024;

/// What an edit, an undo or a redo touched, for a UI to redraw and for a
/// playing song to decide between a live edit and a rebuild
/// ([`NativeDoc::live_edits_of`](super::NativeDoc::live_edits_of)).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Changes {
    /// Pattern index to the rows (first, last, inclusive) that changed.
    pub patterns: BTreeMap<usize, (usize, usize)>,
    /// Patterns were added, removed or reshaped (their count, their rows,
    /// their tracks): refresh lists and sizes. A song that is playing is built
    /// again.
    pub layout: bool,
    /// The order list.
    pub orders: bool,
    /// Title and author.
    pub header: bool,
    /// Initial speed or tempo.
    pub timing: bool,
    /// Track names and colours (a track COUNT change also sets `layout`).
    pub channels: bool,
    /// Pattern names.
    pub names: bool,
    /// Slots whose name, volume or patch changed, or whose `uses` (the cells
    /// that name it, as `instruments()` shows it) changed because a cell began
    /// or stopped naming it (the slot's number, 1-based). A pattern that was
    /// swapped whole sets `layout` instead: re-read `instruments()` then too.
    pub instruments: Vec<usize>,
    /// A slot was filled or cleared.
    pub instrument_list: bool,
    /// Slots whose patch changed in a way a control cannot carry (a node or a
    /// connection, a replaced patch): the song is built again.
    pub patches: Vec<usize>,
    /// Live parameter moves (the slot, the edit); the last for each
    /// (slot, node, parameter) wins. Not listed in the JSON: only their count.
    pub params: Vec<(usize, ParamEdit)>,
    /// Slots whose volume changed.
    pub volumes: Vec<usize>,
    /// (pattern index, track) whose interpolation ranges changed.
    pub interpolations: Vec<(usize, usize)>,
    /// The cells whose content changed, (pattern index, row, track), each
    /// once, up to [`MAX_CELLS`]; past that `cells_overflow` is set and the
    /// list is incomplete. Cells of patterns that were swapped whole are not
    /// listed: those set `layout`.
    pub cells: Vec<(usize, usize, usize)>,
    pub cells_overflow: bool,
}

impl Changes {
    pub fn is_empty(&self) -> bool {
        *self == Changes::default()
    }

    pub(crate) fn cell(&mut self, pattern: usize, row: usize, track: usize) {
        let key = (pattern, row, track);
        if self.cells.contains(&key) {
            return;
        }
        if self.cells.len() >= MAX_CELLS {
            self.cells_overflow = true;
        } else {
            self.cells.push(key);
        }
    }

    pub(crate) fn pattern_rows(&mut self, pattern: usize, first: usize, last: usize) {
        let e = self.patterns.entry(pattern).or_insert((first, last));
        e.0 = e.0.min(first);
        e.1 = e.1.max(last);
    }

    pub(crate) fn instrument(&mut self, number: usize) {
        if !self.instruments.contains(&number) {
            self.instruments.push(number);
            self.instruments.sort_unstable();
        }
    }

    /// A cell began or stopped naming slot `n` (1-130): its `uses` changed.
    pub(crate) fn uses(&mut self, n: Option<u16>) {
        if let Some(n) = n {
            self.instrument(n as usize);
        }
    }

    pub(crate) fn patch(&mut self, number: usize) {
        if !self.patches.contains(&number) {
            self.patches.push(number);
            self.patches.sort_unstable();
        }
    }

    pub(crate) fn volume(&mut self, number: usize) {
        if !self.volumes.contains(&number) {
            self.volumes.push(number);
            self.volumes.sort_unstable();
        }
    }

    /// A live parameter move; a later one for the same parameter replaces it.
    pub(crate) fn param(&mut self, slot: usize, edit: ParamEdit) {
        match self
            .params
            .iter_mut()
            .find(|(s, e)| *s == slot && e.node == edit.node && e.param == edit.param)
        {
            Some(held) => held.1 = edit,
            None => self.params.push((slot, edit)),
        }
    }

    pub(crate) fn interpolation(&mut self, pattern: usize, track: usize) {
        if !self.interpolations.contains(&(pattern, track)) {
            self.interpolations.push((pattern, track));
        }
    }

    /// Folds `other` into this.
    pub(crate) fn merge(&mut self, other: &Changes) {
        for (&p, &(a, b)) in &other.patterns {
            self.pattern_rows(p, a, b);
        }
        for &(p, r, t) in &other.cells {
            self.cell(p, r, t);
        }
        self.cells_overflow |= other.cells_overflow;
        self.layout |= other.layout;
        self.orders |= other.orders;
        self.header |= other.header;
        self.timing |= other.timing;
        self.channels |= other.channels;
        self.names |= other.names;
        self.instrument_list |= other.instrument_list;
        for &i in &other.instruments {
            self.instrument(i);
        }
        for &i in &other.patches {
            self.patch(i);
        }
        for &i in &other.volumes {
            self.volume(i);
        }
        for &(s, e) in &other.params {
            self.param(s, e);
        }
        for &(p, t) in &other.interpolations {
            self.interpolation(p, t);
        }
    }

    /// `{"patterns": [{"pattern", "row0", "row1"}], "layout", "orders",
    /// "header", "timing", "channels", "names", "instruments": [n],
    /// "instrument_list", "patches": [n], "volumes": [n], "interpolations":
    /// [{"pattern", "channel"}], "params": count}`; only what changed is
    /// present. The cells are not here (the host lists them with its own
    /// numbering).
    pub fn to_json(&self) -> Value {
        let mut v = json!({});
        if !self.patterns.is_empty() {
            v["patterns"] = Value::Array(
                self.patterns
                    .iter()
                    .map(|(&p, &(a, b))| json!({"pattern": p, "row0": a, "row1": b}))
                    .collect(),
            );
        }
        for (key, on) in [
            ("layout", self.layout),
            ("orders", self.orders),
            ("header", self.header),
            ("timing", self.timing),
            ("channels", self.channels),
            ("names", self.names),
            ("instrument_list", self.instrument_list),
        ] {
            if on {
                v[key] = json!(true);
            }
        }
        if !self.instruments.is_empty() {
            v["instruments"] = json!(self.instruments);
        }
        if !self.patches.is_empty() {
            v["patches"] = json!(self.patches);
        }
        if !self.volumes.is_empty() {
            v["volumes"] = json!(self.volumes);
        }
        if !self.interpolations.is_empty() {
            v["interpolations"] = Value::Array(
                self.interpolations
                    .iter()
                    .map(|&(p, c)| json!({"pattern": p, "channel": c}))
                    .collect(),
            );
        }
        if !self.params.is_empty() {
            v["params"] = json!(self.params.len());
        }
        v
    }
}

/// One edit a playing song takes without being built again: what
/// `SongControl::SetCell` and `SongControl::SetPatchParam` carry.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LiveEdit {
    /// A cell's new content. `pattern` is the pattern's INDEX (not its place in
    /// the order list), `track` and `row` as in the pattern. Pack it with
    /// [`LiveCell::pack`] for the wire.
    Cell {
        pattern: u16,
        track: u8,
        row: u16,
        cell: LiveCell,
    },
    /// A parameter of the instrument in slot `instrument` (its number, 1-based).
    /// A slot's volume is `ParamEdit { node: PATCH, param: PATCH_GAIN }`, a
    /// macro's base value `PATCH_MACRO0 + n`; everything else a node's parameter.
    PatchParam { instrument: u8, edit: ParamEdit },
}
