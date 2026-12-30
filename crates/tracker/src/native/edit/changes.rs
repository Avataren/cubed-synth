//! What an edit touched ([`Changes`]) and what a playing song can take of it
//! without being built again ([`LiveEdit`]).

use std::collections::BTreeMap;
use std::sync::Arc;

use cubed_dsp::live::ParamEdit;
use serde_json::{json, Value};

use crate::native::{
    Chain, Lanes, LiveCell, Meter, NativeSong, NoteClip, Output, Place, Returns, SongAudio, Strip,
    MAX_TRACKS,
};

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
    /// Clips that changed: (pattern index, track, the clip's `rev` now, 0 when there is none any
    /// more). Those of patterns that were swapped whole are not listed: those set `layout`.
    pub clips: Vec<(usize, usize, u64)>,
    /// Lanes that changed, by track likewise.
    pub lanes: Vec<(usize, usize, u64)>,
    /// Tracks whose strip (fader, pan, sends) changed.
    pub strips: Vec<usize>,
    /// Places whose effects changed, a bit for each: 0 to 31 the tracks, [`SONG_CHAIN`] the song's
    /// ([`chain_places`](Changes::chain_places) names them).
    pub chains: u64,
    /// The output stage or a meter.
    pub mix: bool,
    /// The recorded sound: a recording, a clip of one, or which tracks play them. All of it is
    /// one block with a `rev` of its own ([`NativeDoc::audio`](super::NativeDoc::audio)).
    pub audio: bool,
    /// The fretboard of a track ([`NativeDoc::tab_revs`](super::NativeDoc::tab_revs) says which).
    pub tab: bool,
    /// Tracks were moved, put between others or taken out: for each track there is now, which
    /// one it was before (`None`: it is new). What a host keeps by track (a mute, a selection)
    /// goes with them.
    pub tracks: Option<Vec<Option<usize>>>,
}

/// The bit of the song's own effects in [`Changes::chains`].
pub const SONG_CHAIN: u64 = 1 << MAX_TRACKS;

/// Puts (pattern, track, rev) into a list that names each place once.
fn place(list: &mut Vec<(usize, usize, u64)>, pattern: usize, track: usize, rev: u64) {
    match list
        .iter_mut()
        .find(|(p, t, _)| (*p, *t) == (pattern, track))
    {
        Some(held) => held.2 = rev,
        None => list.push((pattern, track, rev)),
    }
}

fn places_json(list: &[(usize, usize, u64)]) -> Value {
    Value::Array(
        list.iter()
            .map(|&(p, t, rev)| json!({"pattern": p, "channel": t, "rev": rev}))
            .collect(),
    )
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

    pub(crate) fn clip(&mut self, pattern: usize, track: usize, rev: u64) {
        place(&mut self.clips, pattern, track, rev);
    }

    pub(crate) fn lane(&mut self, pattern: usize, track: usize, rev: u64) {
        place(&mut self.lanes, pattern, track, rev);
    }

    pub(crate) fn strip(&mut self, track: usize) {
        if !self.strips.contains(&track) {
            self.strips.push(track);
            self.strips.sort_unstable();
        }
    }

    pub(crate) fn chain(&mut self, place: Place) {
        self.chains |= match place {
            Place::Track(t) => 1 << t,
            Place::Song => SONG_CHAIN,
        };
    }

    /// The places whose effects changed: the tracks in their order, then the song.
    pub fn chain_places(&self) -> impl Iterator<Item = Place> + use<> {
        let chains = self.chains;
        let tracks = (0..MAX_TRACKS as u8).filter(move |t| chains & 1 << t != 0);
        let song = (chains & SONG_CHAIN != 0).then_some(Place::Song);
        tracks.map(Place::Track).chain(song)
    }

    /// Every track of every pattern may be another one than it was.
    pub(crate) fn all_tracks(&mut self, song: &NativeSong) {
        self.layout = true;
        self.channels = true;
        for (i, p) in song.patterns.iter().enumerate() {
            self.pattern_rows(i, 0, (p.rows as usize).saturating_sub(1));
        }
    }

    /// Tracks changed places: the one at `t` now was at `was(t)`. After others that did.
    pub(crate) fn rearrange(&mut self, was: impl Fn(usize) -> Option<usize>) {
        let before = self.tracks.take();
        let first = |t: usize| match (&before, was(t)?) {
            (Some(before), t) => before.get(t).copied().flatten(),
            (None, t) => Some(t),
        };
        self.tracks = Some((0..MAX_TRACKS).map(first).collect());
    }

    /// The song has `count` tracks, now that all is done.
    pub(crate) fn fit_tracks(&mut self, count: usize) {
        if let Some(tracks) = &mut self.tracks {
            tracks.truncate(count);
        }
    }

    /// Whether clips, lanes, strips, effects, the output, a meter or the recorded sound changed.
    pub fn touches_clips_or_mix(&self) -> bool {
        self.mix
            || self.audio
            || !self.clips.is_empty()
            || !self.lanes.is_empty()
            || !self.strips.is_empty()
            || self.chains != 0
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
        for &(p, t, rev) in &other.clips {
            self.clip(p, t, rev);
        }
        for &(p, t, rev) in &other.lanes {
            self.lane(p, t, rev);
        }
        for &t in &other.strips {
            self.strip(t);
        }
        self.chains |= other.chains;
        self.mix |= other.mix;
        self.audio |= other.audio;
        self.tab |= other.tab;
        if let Some(tracks) = &other.tracks {
            self.rearrange(|t| tracks.get(t).copied().flatten());
        }
    }

    /// `{"patterns": [{"pattern", "row0", "row1"}], "layout", "orders",
    /// "header", "timing", "channels", "names", "instruments": [n],
    /// "instrument_list", "patches": [n], "volumes": [n], "interpolations":
    /// [{"pattern", "channel"}], "params": count, "clips": [{"pattern", "channel",
    /// "rev"}], "lanes": [..] likewise, "strips": [channel], "chains": [channel or "song"], "mix", "audio", "tab", "tracks": [for each track
    /// now, the one it was before; -1 for a new one]}`; only what changed is present. The cells are not here (the host lists them with its own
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
            ("mix", self.mix),
            ("audio", self.audio),
            ("tab", self.tab),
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
        if !self.clips.is_empty() {
            v["clips"] = places_json(&self.clips);
        }
        if !self.lanes.is_empty() {
            v["lanes"] = places_json(&self.lanes);
        }
        if !self.strips.is_empty() {
            v["strips"] = json!(self.strips);
        }
        if self.chains != 0 {
            let place = |p| match p {
                Place::Track(t) => json!(t),
                Place::Song => json!("song"),
            };
            v["chains"] = self.chain_places().map(place).collect();
        }
        if let Some(tracks) = &self.tracks {
            v["tracks"] = tracks
                .iter()
                .map(|was| was.map_or(-1, |t| t as i64))
                .collect();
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

/// One edit of a song that plays its clips, lanes and strips: a [`LiveEdit`], or a block to
/// swap in whole. What [`NativeDoc::song_edits_of`](super::NativeDoc::song_edits_of) gives a
/// player that can take them.
#[derive(Clone, Debug, PartialEq)]
pub enum SongEdit {
    Live(LiveEdit),
    /// The track's clip in the pattern (its index), or none any more.
    Clip {
        pattern: u16,
        channel: u8,
        clip: Option<Arc<NoteClip>>,
    },
    Lanes {
        pattern: u16,
        channel: u8,
        lanes: Option<Arc<Lanes>>,
    },
    Strip {
        channel: u8,
        strip: Strip,
    },
    /// The effects of a track or of the song, or none any more.
    Chain {
        place: Place,
        chain: Option<Arc<Chain>>,
    },
    /// The effects all tracks send to.
    Returns(Returns),
    Output(Option<Output>),
    /// The song's meter.
    Meter(Meter),
    /// Everything recorded in the song, or none any more. The recordings are shared with the
    /// song's own: a player knows one it has by its [`key`](crate::native::Recording::key).
    Audio(Option<Arc<SongAudio>>),
}
