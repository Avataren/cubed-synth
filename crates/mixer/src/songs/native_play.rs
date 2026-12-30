//! What a native song's clips and lanes are made into to be played: blocks that are built off
//! the audio thread and only read on it. [`ClipPlay`] is a track's notes in a pattern,
//! [`LanesPlay`] its lanes, [`SongPlay`] all of them by pattern and track, and [`SongNeeds`]
//! which engines the song asks for. Each block can be replaced by itself while the song plays
//! ([`SongData`](super::SongData)).

use std::collections::HashMap;
use std::sync::Arc;

use cubed_dsp::catalog;
use cubed_dsp::live::node_key;
use cubed_dsp::patch_edit::PatchDoc;
use cubed_tracker::native::clip::{self, curve_place};
use cubed_tracker::native::{
    pattern_key, Lanes, Meter, NativeProgram, NativeSong, Note, NoteClip, Target, MAX_TRACKS,
};

use super::native_audio::audio_slots;
use super::native_bank::{slots_to_build, BankSlot, NativeBuild, SLOTS};
use super::native_engine::{kit_of, EngineNeed, ParamLane};
use super::native_moves::TrackMoves;
use super::native_rows::TICKS_PER_ROW;
use super::native_strips::{CellPaths, StripUse};

pub(super) mod ways;

use ways::Way;

/// What a look for the notes that are under way reads of each: there may be tens of thousands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Head {
    pub tick: u16,
    pub len: u16,
    pub pitch: u8,
    pub mute: bool,
    /// It says how it is played.
    pub says: bool,
}

/// The notes of a track in a pattern, in the order they are played.
#[derive(Clone, Debug, PartialEq)]
pub struct ClipPlay {
    pub(super) slot: u8,
    /// How much of their velocities the patch is told, 0-1
    /// (`cubed_tracker::native::NoteClip::touch`).
    pub(super) touch: f32,
    pub(super) notes: Box<[Note]>,
    pub(super) heads: Box<[Head]>,
    /// How each of them goes on; empty if none of them says how it is played.
    ways: Box<[Way]>,
    /// Where the note of an id is, by id.
    ids: Box<[(u32, u16)]>,
    /// The longest note: how far back one may have started that still sounds.
    pub(super) longest: u32,
}

impl ClipPlay {
    pub fn new(clip: &NoteClip) -> ClipPlay {
        ClipPlay::of_notes(clip.instrument, clip.notes.clone()).with_touch(clip.touch)
    }

    /// `slot`: the instrument, 1-130. Notes past the most a clip may have are left out.
    pub fn of_notes(slot: u8, mut notes: Vec<Note>) -> ClipPlay {
        notes.sort_by_key(|n| (n.tick, n.pitch));
        notes.truncate(clip::MAX_CLIP_NOTES);
        for note in &mut notes {
            note.len = note.len.max(1);
            note.pitch = note.pitch.min(127);
            note.vel = note.vel.clamp(1, 127);
        }
        let ids = notes.iter().enumerate().filter(|(_, n)| n.id != 0);
        let mut ids: Vec<_> = ids.map(|(i, n)| (n.id, i as u16)).collect();
        ids.sort_unstable();
        let ways = ways::of(&notes);
        let heads = notes.iter().map(|n| Head {
            tick: n.tick,
            len: n.len,
            pitch: n.pitch,
            mute: n.mute,
            says: !n.play.is_plain(),
        });
        let heads = heads.collect();
        let lengths = notes.iter().map(|n| n.len as u32);
        ClipPlay {
            slot,
            touch: 1.0,
            longest: lengths.chain(ways.iter().map(|w| w.end)).max().unwrap_or(0),
            ways,
            heads,
            ids: ids.into(),
            notes: notes.into(),
        }
    }

    pub fn slot(&self) -> u8 {
        self.slot
    }

    /// The patch is told this much of the velocities, 0-1.
    pub fn with_touch(mut self, touch: f32) -> ClipPlay {
        if touch.is_finite() {
            self.touch = touch.clamp(0.0, 1.0);
        }
        self
    }

    pub fn touch(&self) -> f32 {
        self.touch
    }

    pub fn notes(&self) -> &[Note] {
        &self.notes
    }

    /// The place of the note of an id.
    pub(super) fn place(&self, id: u32) -> Option<usize> {
        let at = self.ids.binary_search_by_key(&id, |(id, _)| *id).ok()?;
        Some(self.ids[at].1 as usize)
    }

    #[cfg(test)]
    fn note(&self, id: u32) -> Option<&Note> {
        self.notes.get(self.place(id)?)
    }

    /// Whether a note says how it is played.
    pub(super) fn says(&self, n: usize) -> bool {
        self.heads.get(n).is_some_and(|head| head.says)
    }

    /// How a note goes on.
    pub(super) fn way(&self, n: usize) -> Way {
        match self.ways.get(n) {
            Some(way) => *way,
            None => self.notes.get(n).map_or(Way::default(), Way::plain),
        }
    }
}

/// What a lane moves.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LaneTarget {
    Volume,
    Pan,
    Pitch,
    Macro(u8),
    Reverb,
    Chorus,
    Param(ParamLane),
}

/// A point of a lane, its value put on the target's own scale.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spot {
    pub tick: u16,
    pub hold: bool,
    pub curve: f32,
    pub at: f32,
}

/// One lane, ready to be read: values are within the target's range whatever the file says.
#[derive(Clone, Debug, PartialEq)]
pub struct LanePlay {
    pub(super) target: LaneTarget,
    pub(super) spots: Box<[Spot]>,
}

impl LanePlay {
    /// `None` for a lane without points. The values are the target's own (a parameter's as the
    /// patch has it).
    pub fn new(target: LaneTarget, points: &[clip::Point]) -> Option<LanePlay> {
        let steps = matches!(target, LaneTarget::Param(p) if p.steps());
        let place = |value: f32| match target {
            LaneTarget::Param(param) => param.place(value),
            _ => {
                let (least, most, rest) = Self::range(target);
                if value.is_finite() {
                    value.clamp(least, most)
                } else {
                    rest
                }
            }
        };
        let mut spots: Vec<Spot> = points
            .iter()
            .take(clip::MAX_LANE_POINTS)
            .map(|p| Spot {
                tick: p.tick,
                hold: p.hold || steps,
                curve: if p.curve.is_finite() {
                    p.curve.clamp(-1.0, 1.0)
                } else {
                    0.0
                },
                at: place(p.value),
            })
            .collect();
        spots.sort_by_key(|s| s.tick);
        (!spots.is_empty()).then(|| LanePlay {
            target,
            spots: spots.into(),
        })
    }

    fn range(target: LaneTarget) -> (f32, f32, f32) {
        let known = match target {
            LaneTarget::Volume => Target::Volume,
            LaneTarget::Pan => Target::Pan,
            LaneTarget::Pitch => Target::Pitch,
            LaneTarget::Macro(n) => Target::Macro(n),
            LaneTarget::Reverb => Target::Reverb,
            LaneTarget::Chorus => Target::Chorus,
            LaneTarget::Param(_) => return (0.0, 1.0, 0.0),
        };
        known.range().unwrap_or((0.0, 1.0, 0.0))
    }

    /// A lane of points that are on the target's own scale already, as [`spots`](Self::spots)
    /// gives them: held to its range, whatever they say, and in the order they are in.
    pub fn of_spots(target: LaneTarget, mut spots: Vec<Spot>) -> Option<LanePlay> {
        spots.truncate(clip::MAX_LANE_POINTS);
        for spot in &mut spots {
            spot.curve = if spot.curve.is_finite() {
                spot.curve.clamp(-1.0, 1.0)
            } else {
                0.0
            };
            spot.at = match target {
                LaneTarget::Param(param) if param.steps() => param.place(spot.at),
                LaneTarget::Param(_) if spot.at.is_finite() => spot.at.clamp(0.0, 1.0),
                LaneTarget::Param(_) => 0.0,
                _ => {
                    let (least, most, rest) = Self::range(target);
                    if spot.at.is_finite() {
                        spot.at.clamp(least, most)
                    } else {
                        rest
                    }
                }
            };
        }
        (!spots.is_empty()).then(|| LanePlay {
            target,
            spots: spots.into(),
        })
    }

    pub fn target(&self) -> &LaneTarget {
        &self.target
    }

    pub fn spots(&self) -> &[Spot] {
        &self.spots
    }

    /// Where it is at a tick of the pattern, on the target's own scale: the formula of
    /// `cubed_tracker::native::Lane::value_at`.
    pub(super) fn at(&self, tick: f64) -> f32 {
        let next = self.spots.partition_point(|s| s.tick as f64 <= tick);
        let Some(p) = next.checked_sub(1).map(|i| self.spots[i]) else {
            return self.spots[0].at;
        };
        let Some(q) = self.spots.get(next).filter(|_| !p.hold) else {
            return p.at;
        };
        let u = ((tick - p.tick as f64) / (q.tick - p.tick) as f64) as f32;
        p.at + (q.at - p.at) * curve_place(p.curve, u)
    }

    /// The value it has at a tick, as the editor shows it.
    pub fn value_at(&self, tick: f64) -> f32 {
        let at = self.at(tick);
        match self.target {
            LaneTarget::Param(param) => param.value(at),
            _ => at,
        }
    }
}

/// The lanes of a track in a pattern: those that are on, have points and move something.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LanesPlay {
    pub(super) list: Box<[LanePlay]>,
}

impl LanesPlay {
    /// `nodes` knows the patches the lanes' parameters are in.
    pub fn new(lanes: &Lanes, nodes: &LaneNodes) -> LanesPlay {
        let list = lanes.list.iter().filter(|lane| !lane.off);
        let list = list.filter_map(|lane| {
            let target = match &lane.target {
                Target::Volume => LaneTarget::Volume,
                Target::Pan => LaneTarget::Pan,
                Target::Pitch => LaneTarget::Pitch,
                Target::Macro(n) => LaneTarget::Macro((*n).min(3)),
                Target::Reverb => LaneTarget::Reverb,
                Target::Chorus => LaneTarget::Chorus,
                Target::Param { slot, node, key } => {
                    LaneTarget::Param(nodes.param(*slot, node, key)?)
                }
            };
            LanePlay::new(target, &lane.points)
        });
        LanesPlay::of(list.collect())
    }

    pub fn of(mut list: Vec<LanePlay>) -> LanesPlay {
        list.truncate(clip::MAX_LANES);
        LanesPlay { list: list.into() }
    }

    pub fn list(&self) -> &[LanePlay] {
        &self.list
    }
}

/// The nodes of a song's patches by their ids, for the parameters that lanes name.
#[derive(Clone, Debug, Default)]
pub struct LaneNodes {
    slots: HashMap<u8, HashMap<String, String>>,
}

impl LaneNodes {
    /// The patches that some lane of the song has a parameter of.
    pub fn of_song(song: &NativeSong) -> LaneNodes {
        let mut nodes = LaneNodes::default();
        let tracks = song.patterns.iter().flat_map(|p| &p.tracks);
        for lane in tracks
            .filter_map(|t| t.lanes.as_ref())
            .flat_map(|l| &l.list)
        {
            let Some(slot) = lane.target.slot() else {
                continue;
            };
            if let Some(patch) = song.slot_patch(slot as u32) {
                nodes.add(slot, patch);
            }
        }
        nodes
    }

    /// Reads the patch of a slot, unless it has it already.
    pub fn add(&mut self, slot: u8, patch: &str) {
        self.slots.entry(slot).or_insert_with(|| {
            let mut nodes = HashMap::new();
            let mut read = |patch: &str| {
                if let Ok(doc) = PatchDoc::from_json(patch) {
                    let all = doc.nodes().into_iter().chain(doc.effects());
                    nodes.extend(all.map(|n| (n.id, n.type_name)));
                }
            };
            read(patch);
            for (_, patch) in kit_of(patch).iter().flat_map(|kit| &kit.patches) {
                read(patch);
            }
            nodes
        });
    }

    /// The parameter a target names; `None` if the patch has no such node, or it is none that
    /// a lane moves.
    pub fn param(&self, slot: u8, node: &str, key: &str) -> Option<ParamLane> {
        let type_name = self.slots.get(&slot)?.get(node)?;
        let param = catalog::node_spec(type_name)?.param_index(key)?;
        ParamLane::new(slot, node_key(node)?, type_name, param as u16)
    }
}

/// What a track has in a pattern besides its cells.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TrackPlay {
    pub clip: Option<Arc<ClipPlay>>,
    pub lanes: Option<Arc<LanesPlay>>,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct PatternPlay {
    /// [`pattern_key`] of its id.
    pub(super) key: u64,
    pub(super) meter: Meter,
    /// The meter is the pattern's own, not the song's.
    own_meter: bool,
    pub(super) tracks: Box<[TrackPlay]>,
}

/// The clips and lanes of a whole song, by the patterns of its program.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SongPlay {
    pub(super) patterns: Vec<PatternPlay>,
}

impl SongPlay {
    pub fn of_song(song: &NativeSong) -> SongPlay {
        let nodes = LaneNodes::of_song(song);
        let mut play = SongPlay::default();
        for (p, pattern) in song.patterns.iter().enumerate() {
            let meter = song.meter(p);
            play.add_pattern(pattern_key(&pattern.id), meter, pattern.meter.is_some());
            for (t, track) in pattern.tracks.iter().take(MAX_TRACKS).enumerate() {
                if let Some(clip) = &track.clip {
                    play.set_clip(p, t, Some(Arc::new(ClipPlay::new(clip))));
                }
                if let Some(lanes) = &track.lanes {
                    play.set_lanes(p, t, Some(Arc::new(LanesPlay::new(lanes, &nodes))));
                }
            }
        }
        play
    }

    /// Adds the next pattern of the program, with nothing in it: the [`pattern_key`] of its id
    /// and its meter, which may be its `own`.
    pub fn add_pattern(&mut self, key: u64, meter: Meter, own: bool) {
        self.patterns.push(PatternPlay {
            key,
            meter,
            own_meter: own,
            tracks: vec![TrackPlay::default(); MAX_TRACKS].into(),
        });
    }

    pub fn track(&self, pattern: usize, track: usize) -> Option<&TrackPlay> {
        self.patterns.get(pattern)?.tracks.get(track)
    }

    /// Puts a block in and gives the one that was there back (or this one, if there is no
    /// such place). Allocation-free.
    pub fn set_clip(
        &mut self,
        pattern: usize,
        track: usize,
        clip: Option<Arc<ClipPlay>>,
    ) -> Option<Arc<ClipPlay>> {
        match self.place(pattern, track) {
            Some(place) => std::mem::replace(&mut place.clip, clip),
            None => clip,
        }
    }

    pub fn set_lanes(
        &mut self,
        pattern: usize,
        track: usize,
        lanes: Option<Arc<LanesPlay>>,
    ) -> Option<Arc<LanesPlay>> {
        match self.place(pattern, track) {
            Some(place) => std::mem::replace(&mut place.lanes, lanes),
            None => lanes,
        }
    }

    fn place(&mut self, pattern: usize, track: usize) -> Option<&mut TrackPlay> {
        self.patterns.get_mut(pattern)?.tracks.get_mut(track)
    }

    /// The meter of the song, or a pattern's own.
    pub(super) fn set_meter(&mut self, pattern: Option<usize>, meter: Meter) {
        for (p, place) in self.patterns.iter_mut().enumerate() {
            if pattern.map_or(!place.own_meter, |pattern| pattern == p) {
                place.meter = meter;
                place.own_meter |= pattern.is_some();
            }
        }
    }

    pub(super) fn meter(&self, pattern: usize) -> Meter {
        let meter = self.patterns.get(pattern).map(|p| p.meter);
        meter.unwrap_or_default()
    }

    /// The pattern of a [`pattern_key`].
    pub(super) fn pattern_of(&self, key: u64) -> Option<usize> {
        self.patterns.iter().position(|p| p.key == key)
    }

    /// Swaps the clips and lanes of the patterns this has too with those `from` has: what an
    /// order list or a pattern was changed around stays as it is.
    pub(super) fn keep_blocks_of(&mut self, from: &mut SongPlay) {
        for pattern in &mut self.patterns {
            if let Some(old) = from.pattern_of(pattern.key) {
                std::mem::swap(&mut pattern.tracks, &mut from.patterns[old].tracks);
            }
        }
    }
}

// ----------------------------------------------------------- what is needed

/// The engines and paths a song asks for. The player is built by it, and a host that edits a
/// playing song compares the song's before and after an edit: what is new it builds and
/// delivers ([`SongNeeds::news`]).
#[derive(Clone, Debug)]
pub struct SongNeeds {
    /// The engines cells play on, one a slot, and the slots asked for.
    pub slots: Vec<BankSlot>,
    /// Which tracks of cells have an engine of their own beside it, and where the strips are.
    pub paths: CellPaths,
    /// The engines clips and keys play on, and cells on a drum kit: one a track and slot.
    pub engines: Vec<EngineNeed>,
    /// The tracks and slots there was no room for ([`NativeBuild::engine_limit`]).
    pub left_out: Vec<(u8, u8)>,
    /// What those would have needed.
    unmet: Vec<EngineNeed>,
    /// How many engines more than it may a player can go on with: as many as keys took
    /// ([`NativeBuild::armed`]), which are asked for as it plays.
    spare: usize,
    /// A track sends to the reverb or the chorus.
    pub sends: bool,
}

/// What an edit made necessary; see [`SongNeeds::news`].
#[derive(Clone, Debug, Default)]
pub struct Needed {
    /// The paths have changed: to be delivered before the engines.
    pub paths: Option<CellPaths>,
    /// The engines for cells: of a slot, or of a track on it.
    pub cells: Vec<(BankSlot, Option<u8>)>,
    pub engines: Vec<EngineNeed>,
    pub sends: bool,
}

impl Needed {
    pub fn is_empty(&self) -> bool {
        self.paths.is_none() && self.cells.is_empty() && self.engines.is_empty() && !self.sends
    }
}

/// What went with tracks that are gone.
#[derive(Debug, Default)]
pub(super) struct LeftOver {
    /// So many engines of clips.
    pub engines: usize,
    /// The slots whose engine played for such a track alone.
    pub slots: Vec<u8>,
}

impl SongNeeds {
    pub fn of(song: &NativeSong, program: &NativeProgram, build: &NativeBuild) -> SongNeeds {
        let mut slots = slots_to_build(song, program, build);
        // By track and slot: the keys that are played.
        let mut played: HashMap<(u8, u8), u128> = HashMap::new();
        // And the strings they are played on.
        let mut strung: HashMap<(u8, u8), u16> = HashMap::new();
        for pattern in &song.patterns {
            for (t, track) in pattern.tracks.iter().take(MAX_TRACKS).enumerate() {
                if let Some(clip) = &track.clip {
                    let keys = played.entry((t as u8, clip.instrument)).or_default();
                    for note in &clip.notes {
                        *keys |= 1u128 << note.pitch.min(127);
                    }
                    let strings = strings_of(&clip.notes);
                    if strings != 0 {
                        *strung.entry((t as u8, clip.instrument)).or_default() |= strings;
                    }
                }
            }
        }
        for &(track, slot) in &build.armed {
            if (track as usize) < MAX_TRACKS {
                played.insert((track, slot), u128::MAX);
            }
        }
        // What plays the recordings of a track.
        let audio: Vec<_> = audio_slots(song).collect();
        for &at in &audio {
            played.entry(at).or_default();
        }
        let volumes = slot_volumes(song);
        // A kit's cells play its keys, as clips do.
        let kits: Vec<u8> = slots
            .iter()
            .filter(|s| kit_of(&s.patch).is_some())
            .map(|s| s.slot)
            .collect();
        if !kits.is_empty() {
            cell_keys(program, |track, slot, keys| {
                if kits.contains(&slot) {
                    *played.entry((track, slot)).or_default() |= keys;
                }
            });
            slots.retain(|s| !kits.contains(&s.slot) || build.extra_slots.contains(&s.slot));
        }
        let paths = CellPaths::plan(program, &StripUse::of_song(song), |slot| {
            let patch = slots.iter().find(|s| s.slot == slot);
            patch.is_some_and(|s| CellPaths::follows_level(&s.patch))
        });
        let mut wanted: Vec<_> = played.into_iter().collect();
        // (What somebody is about to play comes first, then what was sung and played already:
        // one engine is a whole track of it.)
        wanted
            .sort_unstable_by_key(|(at, _)| (!build.armed.contains(at), !audio.contains(at), *at));
        let has_own = |s: &BankSlot| paths.own().iter().filter(|(_, own)| *own == s.slot).count();
        let mut room = build
            .engine_limit
            .saturating_sub(slots.iter().map(|s| 1 + has_own(s)).sum());
        let (mut engines, mut unmet, mut spare) = (Vec::new(), Vec::new(), 0);
        for ((track, slot), pitches) in wanted {
            let Some(patch) = song.slot_patch(slot as u32) else {
                continue;
            };
            let strings = strung.get(&(track, slot)).map_or(0, |s| s.count_ones());
            let need = EngineNeed {
                track,
                slot,
                strings: EngineNeed::strings_for(patch, strings as u8),
                patch: patch.clone(),
                volume: volumes.get(slot as usize).copied().unwrap_or(1.0),
                pitches: if kit_of(patch).is_some() { pitches } else { 0 },
            };
            match room.checked_sub(need.engines()) {
                Some(left) => {
                    room = left;
                    if build.armed.contains(&(track, slot)) {
                        spare += need.engines();
                    }
                    engines.push(need);
                }
                None => unmet.push(need),
            }
        }
        let strips = song.studio.iter().flat_map(|s| s.tracks.iter().flatten());
        let sends = strips.clone().any(|s| s.reverb > 0.0 || s.chorus > 0.0)
            || song
                .patterns
                .iter()
                .flat_map(|p| &p.tracks)
                .filter_map(|t| t.lanes.as_ref())
                .flat_map(|l| &l.list)
                .any(|l| matches!(l.target, Target::Reverb | Target::Chorus));
        SongNeeds {
            slots,
            paths,
            engines,
            left_out: unmet.iter().map(|need| (need.track, need.slot)).collect(),
            unmet,
            spare,
            sends,
        }
    }

    /// A key that is played takes no engine from a track that sounds: what `before` has and
    /// lost its place to keys keeps it, and the player is over its limit by those keys. (No
    /// further: one key after the other would build an engine each.) To be asked before
    /// [`news`](Self::news).
    pub fn hold(&mut self, before: &SongNeeds) {
        let at = |need: &EngineNeed| (need.track, need.slot);
        for need in std::mem::take(&mut self.unmet) {
            let had = before.engines.iter().any(|old| at(old) == at(&need));
            match self.spare.checked_sub(need.engines()).filter(|_| had) {
                Some(left) => {
                    self.spare = left;
                    self.engines.push(need);
                }
                None => self.unmet.push(need),
            }
        }
        self.left_out = self.unmet.iter().map(at).collect();
    }

    /// These are the needs of a song that was edited, and `before` is what the player has: what
    /// sounds is to stay with its track. With `moves` the tracks are at other places, and all
    /// that was a track's alone goes when it does. `chained`: the tracks with effects, a bit
    /// each; `users`: the tracks that play each slot. **Allocates.**
    pub(super) fn go_on_from(
        &mut self,
        before: &mut SongNeeds,
        moves: Option<&TrackMoves>,
        chained: u32,
        users: &[u32],
    ) -> LeftOver {
        let mut left = LeftOver::default();
        if let Some(moves) = moves {
            let count = before.engines.len();
            before.engines.retain(|need| !moves.is_gone(need.track));
            for need in before.engines.iter_mut().chain(&mut before.unmet) {
                need.track = moves.to(need.track);
            }
            left.engines = count - before.engines.len();
            let theirs = |slot: &u8| {
                let track = before.paths.strip_of(*slot);
                track.is_some_and(|track| moves.is_gone(track))
            };
            left.slots = (1..=SLOTS as u8).filter(theirs).collect();
            before.paths.move_tracks(moves);
            for &slot in &left.slots {
                before.paths.leave(slot);
            }
        }
        // (Those that go on have had engines to themselves until now.)
        for &slot in &left.slots {
            self.paths.part(slot, users[slot as usize]);
        }
        self.paths.stay_with(&before.paths, chained, users);
        left
    }

    /// The engines of these slots went with the track they played for. To be said once the
    /// [`news`](Self::news) are worked out: till then the slots tell of which patches the
    /// engines are that other tracks have to themselves.
    pub(super) fn let_go(&mut self, left: &LeftOver) {
        self.slots.retain(|s| !left.slots.contains(&s.slot));
    }

    /// What a player that has everything `before` asked for lacks. An engine whose patch, kit
    /// keys or volume differ is asked for anew (it takes the place of the old one).
    pub fn news(&self, before: &SongNeeds) -> Needed {
        let same_patch = |a: &Arc<str>, b: &Arc<str>| Arc::ptr_eq(a, b) || a == b;
        let known = |slot: &BankSlot| {
            let old = before.slots.iter().find(|s| s.slot == slot.slot);
            old.is_some_and(|s| same_patch(&s.patch, &slot.patch) && s.volume == slot.volume)
        };
        let mut cells: Vec<_> = self.slots.iter().filter(|s| !known(s)).cloned().collect();
        let mut cells: Vec<_> = cells.drain(..).map(|s| (s, None)).collect();
        for &(track, slot) in self.paths.own() {
            let Some(slot) = self.slots.iter().find(|s| s.slot == slot) else {
                continue;
            };
            if !known(slot) || !before.paths.own().contains(&(track, slot.slot)) {
                cells.push((slot.clone(), Some(track)));
            }
        }
        let has = |need: &&EngineNeed| {
            before.engines.iter().any(|old| {
                (old.track, old.slot, old.volume) == (need.track, need.slot, need.volume)
                    && same_patch(&old.patch, &need.patch)
                    && need.pitches & !old.pitches == 0
                    && need.strings <= old.strings
            })
        };
        Needed {
            paths: (self.paths != before.paths).then(|| self.paths.clone()),
            cells,
            engines: self.engines.iter().filter(|n| !has(n)).cloned().collect(),
            sends: self.sends && !before.sends,
        }
    }

    /// Takes everything `before` had that was not asked for any more as there still: a player
    /// keeps an engine nobody plays. For the next [`news`](Self::news). One whose instrument
    /// has another patch or volume in `song`, which these are the needs of, is there but not
    /// what anybody wants (its patch is empty here).
    pub fn keep(&mut self, before: &SongNeeds, song: &NativeSong) {
        let volumes = slot_volumes(song);
        let dated = |slot: u8, patch: &Arc<str>, volume: f32| {
            let same = |now: &Arc<str>| Arc::ptr_eq(now, patch) || now == patch;
            !song.slot_patch(slot as u32).is_some_and(same)
                || volumes.get(slot as usize) != Some(&volume)
        };
        let ours = |list: &[EngineNeed], old: &EngineNeed| {
            list.iter()
                .any(|n| (n.track, n.slot) == (old.track, old.slot))
        };
        let engines = before.engines.iter();
        let gone: Vec<_> = engines
            .filter(|o| !ours(&self.engines, o))
            .cloned()
            .map(|mut old| {
                if dated(old.slot, &old.patch, old.volume) {
                    old.patch = Arc::from("");
                }
                old
            })
            .collect();
        self.engines.extend(gone);
        let slots = before.slots.iter();
        let gone: Vec<_> = slots
            .filter(|o| !self.slots.iter().any(|s| s.slot == o.slot))
            .cloned()
            .map(|mut old| {
                if dated(old.slot, &old.patch, old.volume) {
                    old.patch = Arc::from("");
                }
                old
            })
            .collect();
        self.slots.extend(gone);
        self.sends |= before.sends;
    }

    /// The engines of a slot are as `now` wants them, though they were built of another version
    /// of its patch: they were told every parameter that changed since.
    pub(super) fn take_as_heard(&mut self, slot: u8, now: &SongNeeds) {
        // (Those of a patch from before the last update were not told.)
        let current = |patch: &Arc<str>| !patch.is_empty();
        let slots = self.slots.iter_mut();
        for old in slots.filter(|s| s.slot == slot && current(&s.patch)) {
            if let Some(new) = now.slots.iter().find(|s| s.slot == slot) {
                (old.patch, old.volume) = (new.patch.clone(), new.volume);
            }
        }
        let engines = self.engines.iter_mut();
        for old in engines.filter(|e| e.slot == slot && current(&e.patch)) {
            if let Some(new) = now.engines.iter().find(|e| e.slot == slot) {
                (old.patch, old.volume) = (new.patch.clone(), new.volume);
            }
        }
    }

    /// The engines of a slot are of no patch any more: they were told parameters, and then the
    /// slot got another patch (which may be the one they were built of).
    pub(super) fn forget(&mut self, slot: u8) {
        for old in self.slots.iter_mut().filter(|s| s.slot == slot) {
            old.patch = Arc::from("");
        }
        for old in self.engines.iter_mut().filter(|e| e.slot == slot) {
            old.patch = Arc::from("");
        }
    }

    /// The synth engines of all of it.
    pub fn count(&self) -> usize {
        let keys: usize = self.engines.iter().map(EngineNeed::engines).sum();
        self.slots.len() + self.paths.own().len() + keys
    }

    /// What to tell of the tracks there was no engine for.
    pub fn warnings(&self) -> impl Iterator<Item = String> + '_ {
        self.left_out.iter().map(|(track, slot)| {
            let track = track + 1;
            format!("track {track}: too many instruments, number {slot:02} is not played")
        })
    }
}

/// The strings that notes are on, a bit each.
pub(super) fn strings_of(notes: &[Note]) -> u16 {
    let strings = notes.iter().map(|n| n.play.string);
    strings
        .filter(|s| *s != 0)
        .fold(0, |all, s| all | 1 << (s & 15))
}

/// The volume of each slot, 0-2; 1 for one that says nothing or has no instrument.
fn slot_volumes(song: &NativeSong) -> [f32; SLOTS + 1] {
    let mut volumes = [1.0f32; SLOTS + 1];
    for slot in &song.slots {
        let named = slot.patch_id.as_deref().is_some_and(|id| !id.is_empty());
        if let Some(volume) = volumes.get_mut(slot.slot as usize).filter(|_| named) {
            let given = slot.volume.as_ref().and_then(|v| v.as_f64());
            *volume = given.map_or(1.0, |v| (v as f32).clamp(0.0, 2.0));
        }
    }
    volumes
}

/// The tracks with a note in their cells that names no instrument, a bit each.
pub(super) fn loose_notes(program: &NativeProgram) -> u32 {
    let mut tracks = 0;
    for pattern in 0..program.pattern_count() {
        for row in 0..program.pattern_rows(pattern).unwrap_or(0) {
            for track in 0..program.tracks().min(MAX_TRACKS) {
                let step = program.step(pattern, row, track);
                let loose = step.is_some_and(|s| s.instrument.is_none() && s.midi.is_some());
                tracks |= (loose as u32) << track;
            }
        }
    }
    tracks
}

/// The keys cells strike: track, slot and a bit for each. None at all for an instrument that is
/// named and strikes none: the slot is a kit now, and what it was before is not to be heard.
fn cell_keys(program: &NativeProgram, mut each: impl FnMut(u8, u8, u128)) {
    let tracks = program.tracks().min(MAX_TRACKS);
    for track in 0..tracks {
        // A row without an instrument plays the one before. Where its pattern has none before
        // it, that is one of another pattern, whichever the song (or a loop, or a jump) comes
        // from: any the track names.
        let (mut named, mut loose) = ([false; SLOTS + 1], 0u128);
        for pattern in 0..program.pattern_count() {
            let mut slot = None;
            for row in 0..program.pattern_rows(pattern).unwrap_or(0) {
                let Some(step) = program.step(pattern, row, track) else {
                    continue;
                };
                if let Some(new) = step.instrument {
                    slot = Some(new);
                    if let Some(named) = named.get_mut(new as usize) {
                        *named = true;
                    }
                    each(track as u8, new, 0);
                }
                let pitch = step.midi.and_then(|m| u8::try_from(m).ok());
                let pitch = pitch.filter(|p| *p < 128);
                match (slot, pitch) {
                    (Some(slot), Some(pitch)) => each(track as u8, slot, 1 << pitch),
                    (None, Some(pitch)) => loose |= 1 << pitch,
                    _ => {}
                }
            }
        }
        for slot in (0..=SLOTS as u8).filter(|slot| loose != 0 && named[*slot as usize]) {
            each(track as u8, slot, loose);
        }
    }
}

const _: () = assert!(TICKS_PER_ROW == clip::TICKS_PER_ROW);

#[cfg(test)]
mod tests {
    use super::*;
    use cubed_tracker::native::Lane;

    fn point(tick: u16, value: f32, hold: bool, curve: f32) -> clip::Point {
        clip::Point {
            tick,
            hold,
            curve,
            value,
            id: 0,
        }
    }

    #[test]
    fn a_lane_is_where_the_tracker_says_it_is_and_never_out_of_its_range() {
        let points = vec![
            point(100, 0.5, false, 0.7),
            point(400, 1e9, false, 0.0),
            point(500, -3.0, true, 0.0),
            point(900, f32::NAN, false, 0.0),
        ];
        let lane = LanePlay::new(LaneTarget::Volume, &points).unwrap();
        let mut held = Lane::new(Target::Volume);
        held.points = points;
        for (p, value) in held.points.iter_mut().zip([0.5, 2.0, 0.0, 1.0]) {
            p.value = value;
        }
        for tick in 0..1100 {
            let tick = tick as f64 + 0.25;
            let expected = held.value_at(tick, |x| x, |x| x).unwrap();
            assert_eq!(lane.value_at(tick), expected, "tick {tick}");
        }
        assert!(LanePlay::new(LaneTarget::Pan, &[]).is_none());
    }

    #[test]
    fn a_parameter_is_held_to_what_it_can_be_and_moves_on_its_own_scale() {
        // (A filter's cutoff, on a scale of octaves.)
        let spec = catalog::node_spec("filter").unwrap();
        let cutoff = spec.param_index("cut").or(spec.param_index("cutoff"));
        let cutoff = cutoff.expect("a cutoff") as u16;
        let param = ParamLane::new(3, 7, "filter", cutoff).unwrap();
        let known = &spec.params[cutoff as usize];
        let points = [
            point(0, -1e30, false, 0.0),
            point(240, f32::INFINITY, false, 0.0),
        ];
        let lane = LanePlay::new(LaneTarget::Param(param), &points).unwrap();
        for tick in [0.0, 60.0, 120.0, 240.0] {
            let value = lane.value_at(tick);
            assert_eq!(value, known.sanitize(value), "tick {tick}");
        }
        let low = known.sanitize(-1e30);
        assert_eq!(lane.value_at(0.0), low);
        let half = known.value_at(0.5 * (lane.spots()[0].at + lane.spots()[1].at));
        assert!((lane.value_at(120.0) - half).abs() <= half.abs() * 1e-5);
        let by_number = ParamLane::from_number(3, 7, param.type_number(), cutoff);
        assert_eq!(by_number, Some(param));
        assert!(ParamLane::new(3, 7, "filter", 999).is_none());
    }

    #[test]
    fn a_clip_is_sorted_and_finds_its_notes_by_id() {
        let note = |tick, pitch, id| Note {
            tick,
            len: 10 * id as u16,
            pitch,
            vel: 100,
            mute: false,
            id,
            play: cubed_tracker::native::tab::Play::default(),
        };
        let clip = ClipPlay::of_notes(4, vec![note(50, 60, 3), note(0, 70, 9), note(0, 64, 5)]);
        let order: Vec<_> = clip.notes().iter().map(|n| n.id).collect();
        assert_eq!(order, [5, 9, 3]);
        assert_eq!(clip.note(9).map(|n| n.pitch), Some(70));
        assert!(clip.note(4).is_none());
        assert_eq!(clip.longest, 90);
    }
}
