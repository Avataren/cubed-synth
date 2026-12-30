//! What a player of a native song surely has, kept by whoever edits the song.
//!
//! An edit is one block or one control to the player, if the player has what the edit asks for:
//! an engine of the track for a clip's instrument, a way for a track's cells to its strip. A
//! [`SongReach`] answers that at once, without reading the song again. Where it says no, the
//! player is brought to the edited song by a [`SongFollow`](super::SongFollow), and the reach is
//! told to [`follow`](SongReach::follow) too. A no that was not necessary costs an update that
//! builds nothing; a yes is never wrong.

use std::collections::HashMap;

use cubed_tracker::native::{
    Chain, Lanes, NativeProgram, NativeSong, NoteClip, Strip, Target, MAX_TRACKS,
};

use super::native_bank::{NativeBuild, SLOTS};
use super::native_chain::{chain_plans, ChainPlan, ChainWay, Place};
use super::native_engine::kit_of;
use super::native_moves::TrackNames;
use super::native_play::{loose_notes, strings_of, LaneNodes, LeftOver, SongNeeds};
use super::native_strips::{slot_users, StripUse};
use crate::midi::StripValues;

/// See the module docs.
#[derive(Clone, Debug)]
pub struct SongReach {
    needs: SongNeeds,
    /// What the tracks asked of their strips when the paths of their cells were laid.
    uses: [StripUse; MAX_TRACKS],
    /// By slot, the tracks whose cells play it.
    users: [u32; SLOTS + 1],
    /// The tracks with a note in their cells that names no instrument, a bit each.
    loose: u32,
    /// The slots that are drum kits.
    kits: Vec<u8>,
    /// For the lanes of parameters.
    nodes: LaneNodes,
    /// The synth engines the player keeps and the song has no use for any more.
    unused: usize,
    /// The effects it has.
    chains: HashMap<Place, ChainPlan>,
    /// Its tracks, which take their engines along when they move.
    tracks: TrackNames,
}

impl SongReach {
    /// For a player that is built of `song` with `build`. An error says why the song cannot be
    /// played. **Allocates, and reads the whole song.**
    pub fn of(song: &NativeSong, build: &NativeBuild) -> Result<SongReach, String> {
        let program = NativeProgram::build(song)?;
        let slots = song.slots.iter().filter_map(|s| u8::try_from(s.slot).ok());
        let kit = |slot: &u8| {
            song.slot_patch(*slot as u32)
                .is_some_and(|p| kit_of(p).is_some())
        };
        Ok(SongReach {
            needs: SongNeeds::of(song, &program, build),
            uses: StripUse::of_song(song),
            users: slot_users(&program),
            loose: loose_notes(&program),
            kits: slots.filter(kit).collect(),
            nodes: LaneNodes::of_song(song),
            unused: 0,
            chains: chain_plans(song).into_iter().collect(),
            tracks: TrackNames::of(song),
        })
    }

    /// The player is given an update to `song` ([`SongFollow::update`](super::SongFollow::update)):
    /// it has what that asks for, and what it had.
    pub fn follow(&mut self, song: &NativeSong, build: &NativeBuild) -> Result<(), String> {
        let mut now = SongReach::of(song, build)?;
        let moves = self.tracks.follow(song);
        now.tracks = std::mem::take(&mut self.tracks);
        let chained = now.tracks.chained();
        let mut left = LeftOver::default();
        if chained != 0 || moves.is_some() {
            let before = &mut self.needs;
            left = now
                .needs
                .go_on_from(before, moves.as_ref(), chained, &now.users);
        }
        now.needs.hold(&self.needs);
        let wanted = now.needs.count();
        self.needs.let_go(&left);
        now.needs.keep(&self.needs, song);
        now.unused = now.needs.count() - wanted;
        *self = now;
        Ok(())
    }

    /// The tracks and slots there was no room for.
    pub fn left_out(&self) -> &[(u8, u8)] {
        &self.needs.left_out
    }

    /// The synth engines the player has.
    pub fn engines(&self) -> usize {
        self.needs.count()
    }

    /// Those among them that the song has no use for any more: a song that is built again is
    /// rid of them.
    pub fn unused(&self) -> usize {
        self.unused
    }

    /// The nodes of the song's patches, to read a lane by
    /// ([`LanesPlay::new`](super::LanesPlay::new)).
    pub fn nodes(&mut self, song: &NativeSong, lanes: &Lanes) -> &LaneNodes {
        for lane in &lanes.list {
            if let Target::Param { slot, .. } = &lane.target {
                if let Some(patch) = song.slot_patch(*slot as u32) {
                    self.nodes.add(*slot, patch);
                }
            }
        }
        &self.nodes
    }

    /// Whether there is an engine of the track for the key of an instrument, or the instrument
    /// has nothing to play it with.
    pub fn has_key(&self, song: &NativeSong, track: u8, slot: u8, pitch: u8) -> bool {
        self.has_keys(song, track, slot, 1u128 << pitch.min(127))
    }

    fn has_keys(&self, song: &NativeSong, track: u8, slot: u8, keys: u128) -> bool {
        let of_track = |at: (u8, u8)| at == (track, slot);
        let kit = self.kits.contains(&slot);
        let engine = |e: &super::EngineNeed| {
            of_track((e.track, e.slot)) && !e.patch.is_empty() && (!kit || keys & !e.pitches == 0)
        };
        self.needs.engines.iter().any(engine)
            || self.needs.left_out.iter().copied().any(of_track)
            || song.slot_patch(slot as u32).is_none()
    }

    /// Whether every key of an instrument can be played on a track
    /// ([`NativeBuild::armed`]). Not where there was no room for the engine.
    pub fn is_armed(&self, song: &NativeSong, track: u8, slot: u8) -> bool {
        self.has_keys(song, track, slot, u128::MAX) && !self.needs.left_out.contains(&(track, slot))
    }

    /// Whether an instrument is a drum kit. Its previews need an engine of some track
    /// ([`NativeBuild::armed`]), which has all its keys.
    pub fn is_kit(&self, slot: u8) -> bool {
        self.kits.contains(&slot)
    }

    /// Whether nothing of an instrument is heard or waits to be: no engine has its patch, and no
    /// cell or clip of the song names it. Whatever is done to it needs no update then.
    pub fn is_idle(&self, song: &NativeSong, slot: u8) -> bool {
        let mut tracks = song.patterns.iter().flat_map(|p| &p.tracks);
        !self.has_slot(slot)
            && !self
                .needs
                .engines
                .iter()
                .any(|e| e.slot == slot && !e.patch.is_empty())
            && !self.needs.left_out.iter().any(|(_, s)| *s == slot)
            && self
                .users
                .get(slot as usize)
                .is_none_or(|users| *users == 0)
            && !tracks.any(|t| t.clip.as_ref().is_some_and(|c| c.instrument == slot))
    }

    /// Whether there is an engine for the cells of a slot, of the patch it has.
    fn has_slot(&self, slot: u8) -> bool {
        let mut slots = self.needs.slots.iter();
        slots.any(|s| s.slot == slot && !s.patch.is_empty())
    }

    /// Whether a preview of an instrument sounds.
    pub fn has_preview(&self, song: &NativeSong, slot: u8, pitch: u8) -> bool {
        let kit = self.kits.contains(&slot);
        let strikes = |e: &super::EngineNeed| {
            e.slot == slot && !e.patch.is_empty() && (!kit || e.pitches >> pitch & 1 == 1)
        };
        (!kit && self.has_slot(slot))
            || self.needs.engines.iter().any(strikes)
            || song.slot_patch(slot as u32).is_none()
    }

    pub fn takes_clip(&self, song: &NativeSong, track: u8, clip: &NoteClip) -> bool {
        let keys = clip.notes.iter();
        let keys = keys.fold(0u128, |keys, n| keys | 1 << n.pitch.min(127));
        self.has_keys(song, track, clip.instrument, keys) && self.has_strings(song, track, clip)
    }

    /// Whether the engine for a clip has a voice for each of its strings.
    fn has_strings(&self, song: &NativeSong, track: u8, clip: &NoteClip) -> bool {
        let strings = strings_of(&clip.notes).count_ones() as u8;
        let slot = clip.instrument;
        let Some(patch) = song.slot_patch(slot as u32).filter(|_| strings > 1) else {
            return true;
        };
        let wanted = super::EngineNeed::strings_for(patch, strings);
        let mut engines = self.needs.engines.iter();
        engines.all(|e| (e.track, e.slot) != (track, slot) || e.strings >= wanted)
    }

    pub fn takes_lanes(&mut self, track: u8, lanes: &Lanes) -> bool {
        let mut used = StripUse::default();
        for lane in lanes.list.iter().filter(|lane| !lane.points.is_empty()) {
            match lane.target {
                Target::Volume => used.volume = true,
                Target::Reverb | Target::Chorus if !self.needs.sends => return false,
                _ => used.rest = true,
            }
        }
        self.takes_use(track, used)
    }

    pub fn takes_strip(&mut self, track: u8, strip: &Strip) -> bool {
        if (strip.reverb > 0.0 || strip.chorus > 0.0) && !self.needs.sends {
            return false;
        }
        let mut used = StripUse::default();
        used.add(&StripValues::from(strip));
        self.takes_use(track, used)
    }

    /// How the player gets an edited chain (`None`: the place has none any more), which it is
    /// taken to have from now on. No way: it is to be brought to the edited song by an update,
    /// for a track that has effects, or that one of them listens to, shares an engine with
    /// others.
    pub fn takes_chain(&mut self, place: Place, chain: Option<&Chain>) -> Option<ChainWay> {
        let plan = chain.map(ChainPlan::from).unwrap_or_default();
        let ours = match place {
            Place::Track(track) if !plan.is_empty() => 1u32.checked_shl(track as u32).unwrap_or(0),
            _ => 0,
        };
        let through = StripUse {
            rest: true,
            ..StripUse::default()
        };
        for track in (0..MAX_TRACKS as u8).filter(|t| (ours | plan.keys()) >> t & 1 == 1) {
            if !self.takes_use(track, through) {
                return None;
            }
        }
        if !plan.is_empty() {
            self.tracks.note_effects(place);
        }
        let was = match plan.is_empty() {
            true => self.chains.remove(&place),
            false => self.chains.insert(place, plan.clone()),
        };
        Some(plan.way_from(&was.unwrap_or_default(), place))
    }

    /// The numbers of the effects the player has in a place.
    pub fn effects(&self, place: Place) -> Vec<u32> {
        let plan = self.chains.get(&place);
        let effects = plan.map(|plan| plan.played().iter().map(|e| e.id));
        effects.map_or_else(Vec::new, Iterator::collect)
    }

    /// Whether the track's sound reaches its strip already, if it asks for that now. What a clip
    /// plays always does.
    fn takes_use(&mut self, track: u8, used: StripUse) -> bool {
        let Some(asked) = self.uses.get_mut(track as usize) else {
            return true;
        };
        let now = StripUse {
            volume: asked.volume || used.volume,
            rest: asked.rest || used.rest,
        };
        let cells = self.users.iter().any(|users| users >> track & 1 == 1);
        if now != *asked && cells {
            return false;
        }
        *asked = now;
        true
    }

    /// A cell that names `slot` (0: it names none, and plays what the cells before it do) and
    /// strikes `key`, if it strikes one.
    pub fn takes_cell(&mut self, song: &NativeSong, track: u8, slot: u8, key: Option<u8>) -> bool {
        let Some(asked) = self.uses.get(track as usize).copied() else {
            return true;
        };
        let bit = 1u32 << track;
        let kits = self.kits.iter().copied();
        let mut kits = kits.filter(|&kit| self.users[kit as usize] & bit != 0);
        if self.loose & bit != 0 && kits.clone().next().is_some() {
            // (Notes after it that name no instrument may play another one now, and strike
            // other keys of it.)
            return false;
        }
        if slot == 0 {
            // (A kit of the track may be what it plays.)
            let takes = kits.all(|kit| key.is_none_or(|key| self.has_key(song, track, kit, key)));
            if takes && key.is_some() {
                self.loose |= bit;
            }
            return takes;
        }
        let Some(users) = self.users.get(slot as usize).copied() else {
            return true;
        };
        if song.slot_patch(slot as u32).is_none() {
            return true;
        }
        if self.kits.contains(&slot) {
            return users & bit != 0 && key.is_none_or(|key| self.has_key(song, track, slot, key));
        }
        if !self.has_slot(slot) {
            return false;
        }
        if users & bit != 0 {
            return true;
        }
        if self.needs.paths.strip_of(slot).is_some() {
            // (It goes through the effects of a track, which may not play it any more.)
            return false;
        }
        // Another track on the slot's engine changes the way of its sound, if one of them has a
        // strip that is in use.
        let at_rest = |t: usize| (users | bit) >> t & 1 == 0 || self.uses[t] == StripUse::default();
        let plain = asked == StripUse::default() && (0..MAX_TRACKS).all(at_rest);
        if plain {
            self.users[slot as usize] |= bit;
        }
        plain
    }
}
