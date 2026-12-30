//! Whole tracks: moved, doubled and taken out, through every pattern and with all that is
//! theirs (cells, ramps, clip, lanes, name, colour, unknown keys of the file, the strip, the
//! effects, the fretboard, and the recorded clips).
//!
//! The patterns of one song may have different numbers of tracks. What a pattern lacks is an
//! empty track: it gets those a move needs, and stays short otherwise.

use std::collections::HashSet;
use std::sync::Arc;

use serde_json::{json, Value};

use super::changes::Changes;
use super::doc::{has_content, moved};
use super::fields;
use super::history::Change;
use super::NativeDoc;
use crate::edit::json::{opt_bool, Res};
use crate::native::clip::MAX_SONG_POINTS;
use crate::native::{Chains, NativeSong, NativeTrack, MAX_TRACKS};

impl NativeDoc {
    fn check_place(&self, channel: usize) -> Res<()> {
        let count = self.tracks();
        if channel >= count {
            return Err(format!(
                "track {channel} does not exist (the song has {count}; tracks count from 0)"
            ));
        }
        Ok(())
    }

    /// The id that names a track once it is gone. Where one that `stays` has the same (only a
    /// strange file has that) there is none: an effect that listened to it would hear that one.
    pub(super) fn gone_id(&self, track: usize, stays: impl Fn(usize) -> bool) -> String {
        let id = self.track_ids(track + 1).pop().unwrap_or_default();
        let mut tracks = self
            .song
            .patterns
            .iter()
            .flat_map(|p| p.tracks.iter().enumerate());
        if tracks.any(|(t, other)| stays(t) && other.id == id) {
            return String::new();
        }
        id
    }

    /// The ids of the song's tracks if it had `count`: those it has, and for each new one the
    /// usual one of its place, or another where a track that was moved has that.
    pub(super) fn track_ids(&self, count: usize) -> Vec<String> {
        let tracks = self.song.patterns.iter().flat_map(|p| &p.tracks);
        let mut taken: HashSet<String> = tracks.map(|t| t.id.clone()).collect();
        // (An effect that listened to a track which is gone must not hear a new one.)
        taken.extend(self.song.gone_keys().map(str::to_owned));
        let mut ids: Vec<String> = Vec::with_capacity(count);
        for index in 0..count {
            let mut there = self
                .song
                .patterns
                .iter()
                .filter_map(|p| p.tracks.get(index));
            let id = there.next().map(|t| t.id.clone()).unwrap_or_else(|| {
                let numbers = (index + 1..).map(|n| format!("T{n:02}"));
                let mut free = numbers.filter(|id| !taken.contains(id));
                free.next().unwrap_or_default()
            });
            taken.insert(id.clone());
            ids.push(id);
        }
        ids
    }

    /// Why a track cannot go without `force`: the first pattern where it has something.
    fn track_in_use(&self, channel: usize) -> Option<usize> {
        self.song.patterns.iter().position(|p| {
            p.tracks.get(channel).is_some_and(|t| {
                t.clip.as_ref().is_some_and(|c| !c.notes.is_empty())
                    || t.lanes.as_ref().is_some_and(|l| l.len() > 0)
                    || t.kept_clip().is_some_and(|k| k.why().is_some())
                    || t.kept_lanes().is_some_and(|k| k.why().is_some())
                    || t.entries.iter().any(has_content)
            })
        })
    }

    /// Gives the patterns that have some of the tracks up to `last`, from `first` on, but not
    /// all, the ones they lack, empty.
    fn fill_tracks(&mut self, first: usize, last: usize) {
        for index in 0..self.song.patterns.len() {
            let pattern = &self.song.patterns[index];
            let count = pattern.tracks.len();
            if count <= first || count > last {
                continue;
            }
            let mut next = (**pattern).clone();
            for t in count..=last {
                let mut track = NativeTrack::new(t);
                let model = self.song.patterns.iter().find_map(|p| p.tracks.get(t));
                if let Some(model) = model {
                    track.id = model.id.clone();
                    track.name = model.name.clone();
                    track.color = model.color.clone();
                }
                next.tracks.push(track);
            }
            self.change(Change::Pattern {
                index,
                pattern: Arc::new(next),
            });
        }
    }

    /// Moves a track to the place `to`, in every pattern and with its strip and effects; the ones
    /// between close up.
    pub fn move_track(&mut self, channel: usize, to: usize) -> Res<Changes> {
        self.check_place(channel)?;
        self.check_place(to)?;
        let ((), changes) = self.edit(|d| {
            if channel == to {
                return Ok(());
            }
            let (first, last) = (channel.min(to), channel.max(to));
            d.fill_tracks(first, last);
            d.change(Change::TrackMove { from: channel, to });
            d.change_mix(|mix| {
                if mix.tracks.len() > first {
                    let count = mix.tracks.len().max(last + 1);
                    mix.tracks.resize(count, None);
                    let strip = mix.tracks.remove(channel);
                    mix.tracks.insert(to, strip);
                }
                mix.chains.move_track(channel, to);
            })?;
            d.fit_chains()?;
            d.move_audio_tracks(|t| Some(moved(t, channel, to)));
            d.move_fretboards(|t| Some(moved(t, channel, to)));
            Ok(())
        })?;
        Ok(changes)
    }

    /// Puts a copy of a track behind it, in every pattern and with its strip and effects.
    /// Returns its place.
    pub fn duplicate_track(&mut self, channel: usize) -> Res<(usize, Changes)> {
        self.check_place(channel)?;
        if self.tracks() >= MAX_TRACKS {
            return Err(format!("a song has 1-{MAX_TRACKS} tracks"));
        }
        let of_all = || self.song.patterns.iter().map(|p| p.tracks.get(channel));
        let notes = of_all().flatten().filter_map(|t| t.clip.as_ref());
        let points = of_all().flatten().filter_map(|t| t.lanes.as_ref());
        let points: usize = points.map(|l| l.points()).sum();
        self.room_for_notes(notes.map(|c| c.notes.len()).sum())?;
        if points > 0 && self.song.note_and_point_count().1 + points > MAX_SONG_POINTS {
            return Err(format!("a song holds {MAX_SONG_POINTS} points in lanes"));
        }
        self.room_for_audio_clips(self.audio_clips_of(channel).count())?;
        self.room_for_copy(channel)?;
        let mut copies: Vec<_> = of_all().map(|t| t.cloned().map(Box::new)).collect();
        let id = self.track_ids(self.tracks() + 1).pop().unwrap_or_default();
        for track in copies.iter_mut().flatten() {
            track.id.clone_from(&id);
            self.number_track(track);
        }
        let at = channel + 1;
        let mut counters = self.counters;
        let ((), changes) = self.edit(|d| {
            d.change(Change::TrackInsert { at, tracks: copies });
            d.change_mix(|mix| {
                if let Some(&strip) = mix.tracks.get(channel) {
                    mix.tracks.insert(at, strip);
                }
                mix.chains.duplicate_track(channel, || counters.effect());
            })?;
            d.counters.effect = counters.effect;
            d.fit_chains()?;
            d.duplicate_audio_track(channel);
            d.duplicate_fretboard(channel);
            Ok(())
        })?;
        Ok((at, changes))
    }

    /// Takes a track out of every pattern, and its strip and effects; the ones behind it move
    /// up. An effect that listens to it hears nothing from then on. Without
    /// `force`, one that has something in it is refused.
    pub fn remove_track(&mut self, channel: usize, force: bool) -> Res<Changes> {
        self.check_place(channel)?;
        if self.tracks() == 1 {
            return Err("a song keeps one track".to_owned());
        }
        if let Some(pattern) = self.track_in_use(channel).filter(|_| !force) {
            return Err(format!(
                "track {channel} has data in pattern {pattern} (pass force to remove it)"
            ));
        }
        if !force {
            self.check_no_audio(channel..channel + 1)?;
        }
        let id = self.gone_id(channel, |t| t != channel);
        let ((), changes) = self.edit(|d| {
            // (A pattern has a track, whatever the others have.)
            if channel == 0 {
                d.fill_tracks(0, 1);
            }
            d.change(Change::TrackRemove { at: channel });
            d.change_mix(|mix| {
                if mix.tracks.len() > channel {
                    mix.tracks.remove(channel);
                }
                mix.chains.remove_track(channel, &id);
            })?;
            d.fit_chains()?;
            let left = |t| match t {
                t if t == channel => None,
                t => Some(t - usize::from(t > channel)),
            };
            d.move_audio_tracks(left);
            d.move_fretboards(left);
            Ok(())
        })?;
        Ok(changes)
    }

    /// Gives a copied track's notes and points ids of their own: an id is one note's in a song.
    pub(super) fn number_track(&mut self, track: &mut NativeTrack) {
        if let Some(clip) = &mut track.clip {
            let clip = Arc::make_mut(clip);
            clip.rev = self.counters.rev();
            for n in &mut clip.notes {
                n.id = self.counters.id();
            }
        }
        if let Some(lanes) = &mut track.lanes {
            let lanes = Arc::make_mut(lanes);
            lanes.rev = self.counters.rev();
            for p in lanes.list.iter_mut().flat_map(|l| &mut l.points) {
                p.id = self.counters.id();
            }
        }
    }

    // ----- as JSON ------------------------------------------------------------------------

    pub(super) fn op_move_track(&mut self, op: &Value) -> Res<Value> {
        fields::only(op, &["channel", "to"])?;
        let changes = self.move_track(fields::index(op, "channel")?, fields::index(op, "to")?)?;
        Ok(json!({"changed": changes.to_json()}))
    }

    pub(super) fn op_duplicate_track(&mut self, op: &Value) -> Res<Value> {
        fields::only(op, &["channel"])?;
        let (channel, changes) = self.duplicate_track(fields::index(op, "channel")?)?;
        Ok(json!({"channel": channel, "changed": changes.to_json()}))
    }

    pub(super) fn op_remove_track(&mut self, op: &Value) -> Res<Value> {
        fields::only(op, &["channel", "force"])?;
        let force = opt_bool(op, "force")?.unwrap_or(false);
        let changes = self.remove_track(fields::index(op, "channel")?, force)?;
        Ok(json!({"changed": changes.to_json()}))
    }
}

// ------------------------------------------------------------------- the effects of tracks

impl NativeSong {
    /// The ids of tracks that are gone and that effects still name.
    pub(super) fn gone_keys(&self) -> impl Iterator<Item = &str> {
        let chains = self.studio.iter().flat_map(|s| s.chains.iter());
        let keys = chains.flat_map(|(_, c)| c.effects.iter().filter_map(|e| e.key.as_ref()));
        keys.filter(|k| k.track.is_none() && !k.id.is_empty())
            .map(|k| &*k.id)
    }
}

impl Chains {
    /// The track at `from` is at `to` now.
    pub(super) fn move_track(&mut self, from: usize, to: usize) {
        if self.tracks.len() > from.min(to) {
            let count = self.tracks.len().max(from.max(to) + 1);
            self.tracks.resize(count, None);
            let chain = self.tracks.remove(from);
            self.tracks.insert(to, chain);
        }
        self.renumber_keys(|t| Some(moved(t as usize, from, to) as u8), "");
        self.tidy();
    }

    /// There is a copy of the track behind it: with the same effects, which get ids of their own.
    pub(super) fn duplicate_track(&mut self, track: usize, mut id: impl FnMut() -> u32) {
        self.renumber_keys(|t| Some(t + u8::from(t as usize > track)), "");
        let Some(chain) = self.tracks.get(track) else {
            return;
        };
        let copy = chain.as_deref().map(|chain| {
            let mut chain = chain.clone();
            let effects = chain.effects.into_iter();
            chain.effects = effects.map(|e| e.numbered(id())).collect();
            Arc::new(chain)
        });
        self.tracks.insert(track + 1, copy);
        self.tidy();
    }

    /// The track, which had this `id`, is gone, and the ones behind it moved up.
    pub(super) fn remove_track(&mut self, track: usize, id: &str) {
        if self.tracks.len() > track {
            self.tracks.remove(track);
        }
        let left = |t: u8| match t as usize {
            t if t == track => None,
            t => Some((t - usize::from(t > track)) as u8),
        };
        self.renumber_keys(left, id);
        self.tidy();
    }
}
