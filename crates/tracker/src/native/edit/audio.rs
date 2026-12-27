//! The edits of recorded sound: which tracks play recordings, the recordings, and the clips on
//! the song's timeline. What a view reads of it is in `audio_reads.rs`, how clips are cut in
//! `audio_clips.rs`, the JSON of the operations in `audio_ops.rs`.

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::sync::Arc;

use super::audio_clips::{self as cuts, Line};
use super::fields::counted;
use super::history::Change;
use super::{Changes, NativeDoc};
use crate::edit::json::Res;
use crate::native::audio::{
    MAX_AUDIO_CLIPS, MAX_CLIP_GAIN, MAX_RECORDINGS, MAX_RECORDING_SECONDS, MAX_SONG_SAMPLES,
    MAX_TAKES,
};
use crate::native::audio_file::MAX_AUDIO_NAME;
use crate::native::{AudioClip, AudioTrack, Recording, SongAudio, SongTimes, Take, SLOT_COUNT};

/// A clip to add, or the changes of one: a field that is none stays as it is, or for a clip to
/// add has its usual value.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AudioSet {
    /// 0 for one to add.
    pub id: u32,
    pub channel: Option<usize>,
    pub order: Option<usize>,
    pub tick: Option<u32>,
    /// All that is left of the recording when a clip to add has none. Never more than that.
    pub seconds: Option<f64>,
    /// In place of all takes there are.
    pub takes: Option<Vec<Take>>,
    /// The same, for one take that starts at `from` (0).
    pub recording: Option<String>,
    /// Alone: where the take that is heard starts.
    pub from: Option<f64>,
    /// Counted from 0.
    pub take: Option<usize>,
    pub gain: Option<f32>,
    /// Seconds. The two never pass each other: the one that is set wins.
    pub fade_in: Option<f64>,
    pub fade_out: Option<f64>,
    pub mute: Option<bool>,
    /// An empty one takes the name away.
    pub name: Option<String>,
}

/// What [`NativeDoc::edit_audio`] does, in one step.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AudioEdit {
    pub add: Vec<AudioSet>,
    pub set: Vec<AudioSet>,
    /// Ids.
    pub remove: Vec<u32>,
    /// Other clips of a track that lie under those added and set are trimmed, split or taken
    /// away, so that nothing sounds twice.
    pub cut: bool,
}

impl AudioSet {
    /// Whether it says what is heard of which recording: then the clip has to fit it.
    fn sets_sound(&self) -> bool {
        self.seconds.is_some() || self.from.is_some() || self.gives_takes()
    }

    fn gives_takes(&self) -> bool {
        self.takes.is_some() || self.recording.is_some()
    }

    /// Puts the changes into a clip. The place and the recordings are checked where the song is.
    fn put(&self, c: &mut AudioClip) -> Res<()> {
        if let Some(channel) = self.channel {
            c.track = u8::try_from(channel).map_err(|_| format!("there is no track {channel}"))?;
        }
        if let Some(order) = self.order {
            c.order = u16::try_from(order).map_err(|_| format!("there is no order {order}"))?;
        }
        if let Some(tick) = self.tick {
            c.tick = tick;
        }
        match (&self.takes, &self.recording, self.from) {
            (Some(takes), None, None) => {
                c.takes.clone_from(takes);
                c.take = 0;
            }
            (Some(_), ..) => {
                return Err("a clip has 'takes', or a 'recording' and 'from'".to_owned())
            }
            (None, Some(recording), from) => {
                c.takes = vec![Take {
                    recording: recording.clone(),
                    from: from.unwrap_or(0.0),
                }];
                c.take = 0;
            }
            (None, None, _) => {}
        }
        if let Some(take) = self.take {
            c.take = take;
        }
        if c.takes.is_empty() || c.takes.len() > MAX_TAKES {
            return Err(format!("a clip has 1 to {MAX_TAKES} takes"));
        }
        if c.take >= c.takes.len() {
            return Err(format!(
                "there is no take {} (the clip has {}, counted from 0)",
                c.take,
                c.takes.len()
            ));
        }
        if let (None, Some(from)) = (&self.recording, self.from) {
            c.takes[c.take].from = from;
        }
        if let Some(seconds) = self.seconds {
            c.seconds = seconds;
        }
        if let Some(gain) = self.gain {
            if !(0.0..=MAX_CLIP_GAIN).contains(&gain) {
                return Err(format!("'gain' {gain} is not 0 to {MAX_CLIP_GAIN}"));
            }
            c.gain = gain;
        }
        for (set, fade, key) in [
            (self.fade_in, &mut c.fade_in, "fade_in"),
            (self.fade_out, &mut c.fade_out, "fade_out"),
        ] {
            if let Some(seconds) = set {
                if !(0.0..=MAX_RECORDING_SECONDS).contains(&seconds) {
                    return Err(format!(
                        "'{key}' {seconds} is not 0 to {MAX_RECORDING_SECONDS} seconds"
                    ));
                }
                *fade = seconds;
            }
        }
        if let Some(mute) = self.mute {
            c.mute = mute;
        }
        if let Some(name) = &self.name {
            let name = checked_name(name)?;
            c.name = (!name.is_empty()).then(|| name.to_owned());
        }
        Ok(())
    }
}

fn checked_name(name: &str) -> Res<&str> {
    let name = name.trim();
    if name.len() > MAX_AUDIO_NAME {
        return Err(format!("a name has at most {MAX_AUDIO_NAME} bytes"));
    }
    Ok(name)
}

/// The clips with these ids, by their place in the list.
fn chosen(audio: &SongAudio, ids: &[u32]) -> Res<Vec<usize>> {
    let places: HashMap<u32, usize> = audio
        .clips
        .iter()
        .enumerate()
        .map(|(i, c)| (c.id, i))
        .collect();
    let mut out = Vec::with_capacity(ids.len());
    for id in ids {
        let place = places.get(id);
        let place = place.ok_or_else(|| format!("there is no recorded clip with the id {id}"))?;
        if !out.contains(place) {
            out.push(*place);
        }
    }
    if out.is_empty() {
        return Err("no clip is named in 'ids'".to_owned());
    }
    Ok(out)
}

fn index_of(audio: &SongAudio, id: u32) -> Res<usize> {
    Ok(chosen(audio, &[id])?[0])
}

fn check_plays(audio: &SongAudio, track: u8) -> Res<()> {
    match audio.slot_of(track as usize) {
        Some(_) => Ok(()),
        None => Err(format!(
            "track {track} plays no recordings (set_audio_track gives it an instrument for them)"
        )),
    }
}

impl NativeDoc {
    // ----- reading --------------------------------------------------------------------------

    /// Everything recorded in the song.
    pub fn audio(&self) -> Option<&Arc<SongAudio>> {
        self.song.audio.as_ref()
    }

    /// The `rev` of the recorded sound, 0 when there is none: a view that keeps it reads the
    /// clips again only when it differs. (Where the clips are in time also depends on the
    /// patterns, the order list and the tempo.)
    pub fn audio_rev(&self) -> u64 {
        self.audio().map_or(0, |a| a.rev)
    }

    /// The instrument the recordings of a track go through, if it plays any.
    pub fn audio_slot(&self, channel: usize) -> Option<u8> {
        self.audio()?.slot_of(channel)
    }

    pub(super) fn audio_clips_of(&self, channel: usize) -> impl Iterator<Item = &AudioClip> {
        let clips = self.audio().into_iter().flat_map(|a| &a.clips);
        clips.filter(move |c| c.track as usize == channel)
    }

    // ----- one block --------------------------------------------------------------------------

    /// Edits the recorded sound, which gets a new `rev` if `f` changed it.
    pub(super) fn change_audio<T>(
        &mut self,
        f: impl FnOnce(&mut SongAudio, &mut Self) -> Res<T>,
    ) -> Res<(T, Changes)> {
        if let Some(why) = self.song.kept_audio().and_then(|k| k.why()) {
            return Err(format!(
                "the song's recorded sound cannot be read here ({why}): it is kept as it is"
            ));
        }
        self.edit(|d| {
            let mut next = d.audio().map(|a| (**a).clone()).unwrap_or_default();
            let value = f(&mut next, d)?;
            if next.clips.len() > MAX_AUDIO_CLIPS {
                return Err(format!("a song holds {MAX_AUDIO_CLIPS} recorded clips"));
            }
            next.sort();
            d.put_audio(next);
            Ok(value)
        })
    }

    /// Records the recorded sound as it is to be, if it is another one.
    fn put_audio(&mut self, mut next: SongAudio) {
        let same = match self.audio() {
            // (A clip that was taken away and made again is another one.)
            Some(now) => {
                let ids = now.clips.iter().map(|c| c.id);
                **now == next && ids.eq(next.clips.iter().map(|c| c.id))
            }
            None => next.is_empty(),
        };
        if same {
            return;
        }
        next.rev = self.counters.rev();
        self.change(Change::Audio {
            audio: (!next.is_empty()).then(|| Arc::new(next)),
            kept: None,
            alone: 0,
        });
    }

    pub(super) fn room_for_audio_clips(&self, more: usize) -> Res<()> {
        let there = self.audio().map_or(0, |a| a.clips.len());
        if more > 0 && there + more > MAX_AUDIO_CLIPS {
            return Err(format!("a song holds {MAX_AUDIO_CLIPS} recorded clips"));
        }
        Ok(())
    }

    // ----- going with the song's own edits ------------------------------------------------------

    /// The places of the order list go elsewhere, or away: their clips go with them.
    pub(super) fn move_audio_orders(&mut self, goes: impl Fn(usize) -> Option<usize>) {
        self.move_clips(|a| {
            a.clips.retain_mut(|c| {
                let order = goes(c.order as usize).and_then(|o| u16::try_from(o).ok());
                c.order = order.unwrap_or(0);
                order.is_some()
            });
        });
    }

    /// The tracks go elsewhere, or away.
    pub(super) fn move_audio_tracks(&mut self, goes: impl Fn(usize) -> Option<usize>) {
        let place = |track: &mut u8| {
            let to = goes(*track as usize).and_then(|t| u8::try_from(t).ok());
            *track = to.unwrap_or(0);
            to.is_some()
        };
        self.move_clips(|a| {
            a.tracks.retain_mut(|t| place(&mut t.track));
            a.clips.retain_mut(|c| place(&mut c.track));
        });
    }

    fn move_clips(&mut self, f: impl FnOnce(&mut SongAudio)) {
        if let Some(audio) = self.audio() {
            let mut next = (**audio).clone();
            f(&mut next);
            next.sort();
            self.put_audio(next);
        }
    }

    /// The copy of a track, behind it, plays what it plays. (There is room for the clips.)
    pub(super) fn duplicate_audio_track(&mut self, channel: usize) {
        self.move_audio_tracks(|t| Some(t + usize::from(t > channel)));
        let mut copies: Vec<AudioClip> = self.audio_clips_of(channel).cloned().collect();
        for c in &mut copies {
            c.track += 1;
            c.id = self.counters.id();
        }
        let slot = self.audio_slot(channel);
        self.move_clips(|a| {
            a.tracks.extend(slot.map(|slot| AudioTrack {
                track: channel as u8 + 1,
                slot,
            }));
            a.clips.extend(copies);
        });
    }

    /// Refuses the loss of recorded clips with their tracks.
    pub(super) fn check_no_audio(&self, tracks: Range<usize>) -> Res<()> {
        let mut clips = self.audio().into_iter().flat_map(|a| &a.clips);
        match clips.find(|c| tracks.contains(&(c.track as usize))) {
            None => Ok(()),
            Some(c) => Err(format!(
                "track {} has recorded clips (pass force to remove them)",
                c.track
            )),
        }
    }

    // ----- tracks and recordings ------------------------------------------------------------------

    /// Makes a track one that plays recordings, through the instrument in a slot, or (`None`)
    /// one that plays none.
    pub fn set_audio_track(&mut self, channel: usize, instrument: Option<u8>) -> Res<Changes> {
        if channel >= self.tracks() {
            return Err(format!(
                "track {channel} does not exist (the song has {}; tracks count from 0)",
                self.tracks()
            ));
        }
        if let Some(n) = instrument.filter(|n| !(1..=SLOT_COUNT).contains(&(*n as usize))) {
            return Err(format!("an instrument is 1 to {SLOT_COUNT}, not {n}"));
        }
        let clips = self.audio_clips_of(channel).count();
        if instrument.is_none() && clips > 0 {
            return Err(format!(
                "track {channel} has {}: remove them first",
                counted(clips, "recorded clip")
            ));
        }
        let ((), changes) = self.change_audio(|a, _| {
            let track = channel as u8;
            let place = a.tracks.iter().position(|t| t.track == track);
            match (place, instrument) {
                (Some(i), Some(slot)) => a.tracks[i].slot = slot,
                (None, Some(slot)) => a.tracks.push(AudioTrack { track, slot }),
                (Some(i), None) => {
                    a.tracks.remove(i);
                }
                (None, None) => {}
            }
            Ok(())
        })?;
        Ok(changes)
    }

    /// Takes a recording into the song. Returns the id it has there. It goes into a file when a
    /// clip has it.
    pub fn add_recording(&mut self, mut recording: Recording) -> Res<(String, Changes)> {
        if recording.is_missing() {
            return Err("the recording has no sound".to_owned());
        }
        recording.name = checked_name(&recording.name)?.to_owned();
        self.change_audio(|a, _| {
            if a.recordings.len() >= MAX_RECORDINGS {
                return Err(format!("a song holds {MAX_RECORDINGS} recordings"));
            }
            if a.samples() + recording.samples.len() > MAX_SONG_SAMPLES {
                return Err(format!(
                    "the song's recordings are too long: together they can have {} MiB (drop_recordings removes those no clip has)",
                    2 * MAX_SONG_SAMPLES / (1024 * 1024)
                ));
            }
            let numbers = a.recordings.iter().filter_map(|r| r.id.strip_prefix('r'));
            let last = numbers.filter_map(|n| n.parse::<u32>().ok()).max();
            let id = format!("r{}", last.unwrap_or(0) as u64 + 1);
            recording.id.clone_from(&id);
            a.recordings.push(Arc::new(recording));
            Ok(id)
        })
    }

    pub fn rename_recording(&mut self, id: &str, name: &str) -> Res<Changes> {
        let name = checked_name(name)?.to_owned();
        let ((), changes) = self.change_audio(|a, _| {
            let found = a.recordings.iter_mut().find(|r| r.id == id);
            let found = found.ok_or_else(|| format!("there is no recording '{id}'"))?;
            Arc::make_mut(found).name = name;
            Ok(())
        })?;
        Ok(changes)
    }

    /// Forgets the recordings that no clip has. Returns how many.
    pub fn drop_recordings(&mut self) -> Res<(usize, Changes)> {
        self.change_audio(|a, _| {
            let count = a.recordings.len();
            a.recordings = a.used().cloned().collect();
            Ok(count - a.recordings.len())
        })
    }

    // ----- clips ---------------------------------------------------------------------------------

    /// Adds, changes and removes clips in one go. Returns the ids of those added.
    pub fn edit_audio(&mut self, edit: &AudioEdit) -> Res<(Vec<u32>, Changes)> {
        let times = self.times();
        self.change_audio(|a, d| {
            if !edit.remove.is_empty() {
                let gone: HashSet<usize> = chosen(a, &edit.remove)?.into_iter().collect();
                let mut i = 0;
                a.clips.retain(|_| {
                    i += 1;
                    !gone.contains(&(i - 1))
                });
            }
            let mut touched = Vec::new();
            for (n, set) in edit.set.iter().enumerate() {
                let at = |e| format!("clip {n} of 'set': {e}");
                let i = index_of(a, set.id).map_err(at)?;
                let mut clip = a.clips[i].clone();
                set.put(&mut clip).map_err(at)?;
                let moved = set.order.is_some() || set.tick.is_some();
                settle(a, &times, &mut clip, set, moved).map_err(at)?;
                a.clips[i] = clip;
                touched.push(set.id);
            }
            let mut ids = Vec::new();
            for (n, add) in edit.add.iter().enumerate() {
                let at = |e| format!("clip {n} of 'add': {e}");
                for (given, key) in [
                    (add.channel.is_some(), "channel"),
                    (add.order.is_some(), "order"),
                    (add.tick.is_some(), "tick"),
                ] {
                    if !given {
                        return Err(at(format!("it has no {key}")));
                    }
                }
                let mut clip = AudioClip {
                    id: 0,
                    track: 0,
                    order: 0,
                    tick: 0,
                    seconds: MAX_RECORDING_SECONDS,
                    takes: Vec::new(),
                    take: 0,
                    gain: 1.0,
                    fade_in: 0.0,
                    fade_out: 0.0,
                    mute: false,
                    name: None,
                };
                if add.takes.is_none() && add.recording.is_none() {
                    return Err(at("it has no recording".to_owned()));
                }
                add.put(&mut clip).map_err(at)?;
                settle(a, &times, &mut clip, add, true).map_err(at)?;
                clip.id = d.counters.id();
                ids.push(clip.id);
                a.clips.push(clip);
            }
            if edit.cut {
                touched.extend(&ids);
                cuts::cut_under(a, &Line(&times), &touched, &mut d.counters);
            }
            Ok(ids)
        })
    }

    /// Moves clips (or with `copy` puts copies of them) by so many ticks of the whole song and
    /// so many tracks, all by the same: as far as the song goes, in both directions. Returns
    /// their ids, or those of the copies, and the ticks they went.
    pub fn move_audio(
        &mut self,
        ids: &[u32],
        ticks: i64,
        channels: i32,
        copy: bool,
        cut: bool,
    ) -> Res<((Vec<u32>, i64), Changes)> {
        let times = self.times();
        self.change_audio(|a, d| {
            let places = chosen(a, ids)?;
            let start = |i: &usize| times.song_tick(a.clips[*i].order, a.clips[*i].tick) as i64;
            let first = places.iter().map(start).min().unwrap_or(0);
            let last = places.iter().map(start).max().unwrap_or(0);
            // (One that is behind the end, as its pattern was made shorter, may come back.)
            let most = (times.ticks() as i64 - 1 - last).max(0);
            let ticks = ticks.clamp(-first, most);
            let mut out = Vec::with_capacity(places.len());
            for i in places {
                let mut clip = a.clips[i].clone();
                let track = clip.track as i64 + channels as i64;
                let track = u8::try_from(track).map_err(|_| format!("there is no track {track}"));
                clip.track = track?;
                check_plays(a, clip.track)?;
                if ticks != 0 {
                    let from = times.song_tick(clip.order, clip.tick) as i64;
                    (clip.order, clip.tick) = times.at_song_tick((from + ticks) as u64);
                }
                if copy {
                    clip.id = d.counters.id();
                    out.push(clip.id);
                    a.clips.push(clip);
                } else {
                    out.push(clip.id);
                    a.clips[i] = clip;
                }
            }
            if cut {
                cuts::cut_under(a, &Line(&times), &out, &mut d.counters);
            }
            Ok((out, ticks))
        })
    }

    /// Moves an edge of a clip to a place of the song; the sound stays where it is. An edge
    /// goes no farther than the recording. Returns the clip as it is then.
    pub fn trim_audio(
        &mut self,
        id: u32,
        start: bool,
        order: usize,
        tick: u32,
    ) -> Res<(AudioClip, Changes)> {
        let times = self.times();
        self.change_audio(|a, _| {
            let i = index_of(a, id)?;
            let (order, tick) = edge_place(&times, order, tick)?;
            let mut clip = a.clips[i].clone();
            if start {
                cuts::trim_start(&mut clip, &Line(&times), (order, tick))?;
            } else {
                let longest = left_of(a, clip.playing()).unwrap_or(0.0);
                cuts::trim_end(&mut clip, &Line(&times), (order, tick), longest)?;
            }
            a.clips[i] = clip.clone();
            Ok(clip)
        })
    }

    /// Splits clips at a place of the song. Each piece keeps all takes and goes on where the
    /// other ends. Returns the ids of the pieces on both sides, of the clips that the place is in.
    pub fn split_audio(
        &mut self,
        ids: &[u32],
        order: usize,
        tick: u32,
    ) -> Res<((Vec<u32>, Vec<u32>), Changes)> {
        let times = self.times();
        self.change_audio(|a, d| {
            let (order, tick) = edge_place(&times, order, tick)?;
            let at = Line(&times).place(order, tick);
            let (mut left, mut right) = (Vec::new(), Vec::new());
            for i in chosen(a, ids)? {
                let line = Line(&times);
                let Some(mut piece) = at.and_then(|at| cuts::split(&mut a.clips[i], &line, at))
                else {
                    continue;
                };
                piece.id = d.counters.id();
                left.push(a.clips[i].id);
                right.push(piece.id);
                a.clips.push(piece);
            }
            Ok((left, right))
        })
    }

    /// Makes one clip of pieces that follow each other, in the song and in their recording.
    /// Returns its id, the first piece's.
    pub fn join_audio(&mut self, ids: &[u32]) -> Res<(u32, Changes)> {
        let times = self.times();
        self.change_audio(|a, _| {
            let places = chosen(a, ids)?;
            let mut pieces: Vec<AudioClip> = places.iter().map(|&i| a.clips[i].clone()).collect();
            let line = Line(&times);
            pieces.sort_by(|a, b| line.start(a).total_cmp(&line.start(b)));
            let mut pieces = pieces.into_iter();
            let mut first = pieces.next().ok_or("no clip is named in 'ids'")?;
            let mut gone = HashSet::new();
            for next in pieces {
                cuts::join(&mut first, &line, &next)?;
                gone.insert(next.id);
            }
            if gone.is_empty() {
                return Err("join_audio needs two clips or more".to_owned());
            }
            let id = first.id;
            a.clips.retain(|c| !gone.contains(&c.id));
            let i = index_of(a, id)?;
            a.clips[i] = first;
            Ok(id)
        })
    }
}

/// A place an edge can be at: the end of a pattern too.
fn edge_place(times: &SongTimes, order: usize, tick: u32) -> Res<(u16, u32)> {
    if order >= times.orders() {
        return Err(format!(
            "order {order} does not exist (the song has {}; orders count from 0)",
            times.orders()
        ));
    }
    Ok((order as u16, tick))
}

/// The seconds of a recording from a take's start on.
fn left_of(audio: &SongAudio, take: &Take) -> Option<f64> {
    Some(audio.recording(&take.recording)?.seconds() - take.from)
}

/// Checks a clip that was made or changed against the song, and fits its length and its fades
/// to its recordings.
fn settle(
    audio: &SongAudio,
    times: &SongTimes,
    c: &mut AudioClip,
    set: &AudioSet,
    moved: bool,
) -> Res<()> {
    check_plays(audio, c.track)?;
    if moved {
        edge_place(times, c.order as usize, c.tick)?;
        let ticks = times.ticks_at(c.order);
        if c.tick >= ticks {
            return Err(format!(
                "tick {} is past the end of the pattern at order {} ({ticks} ticks)",
                c.tick, c.order
            ));
        }
    }
    if set.sets_sound() {
        let mut longest = 0.0f64;
        for (i, t) in c.takes.iter().enumerate() {
            let left = left_of(audio, t);
            let left = left.ok_or_else(|| format!("there is no recording '{}'", t.recording))?;
            // (A piece of a clip has all of its takes, also one that ends before the piece.)
            let given = set.gives_takes() || (set.from.is_some() && i == c.take);
            let within = (0.0..=MAX_RECORDING_SECONDS).contains(&t.from) && left >= cuts::SHORTEST;
            if given && !within {
                return Err(format!(
                    "'from' {} is not in the recording '{}'",
                    t.from, t.recording
                ));
            }
            longest = longest.max(left);
        }
        if !(cuts::SHORTEST..=MAX_RECORDING_SECONDS).contains(&c.seconds) {
            return Err(format!(
                "'seconds' {} is not {} to {MAX_RECORDING_SECONDS}",
                c.seconds,
                cuts::SHORTEST
            ));
        }
        if longest < cuts::SHORTEST {
            return Err("no take of the clip has sound there".to_owned());
        }
        c.seconds = c.seconds.min(longest);
    }
    cuts::fit_fades(c, set.fade_out.is_some() && set.fade_in.is_none());
    Ok(())
}
