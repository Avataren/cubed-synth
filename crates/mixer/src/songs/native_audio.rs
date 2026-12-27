//! The recordings of a native song made ready to be played: [`AudioPlay`], a block like those of
//! its notes ([`SongData::Audio`](super::SongData::Audio)), built off the audio thread and only
//! read on it.
//!
//! It has, for each track that plays recordings, its clips in the order the song comes to them,
//! each with what it takes to read its recording at the output's rate, and the times of the
//! song's places, to find out what is under way where the song is started in its middle. The
//! sound itself is shared with the document and never copied.

use std::ops::Range;
use std::sync::Arc;

use cubed_dsp::resample::Resampler;
use cubed_tracker::native::audio::{MAX_CLIP_GAIN, MIN_CLIP_SECONDS};
use cubed_tracker::native::{AudioTrack, NativeSong, Recording, SongAudio, SongTimes, MAX_TRACKS};

use super::native_bank::SLOTS;

/// A track that plays recordings.
#[derive(Clone, Debug, PartialEq)]
pub struct AudioPlayTrack {
    pub track: u8,
    /// The instrument (1-130) whose patch hears them.
    pub slot: u8,
    pub clips: Vec<AudioPlayClip>,
}

/// A stretch of a recording at a place of the song: an `AudioClip` with the take that is heard.
#[derive(Clone, Debug, PartialEq)]
pub struct AudioPlayClip {
    /// The clip's id in the song. Two pieces of one that was split have an id each.
    pub id: u32,
    /// A place of the order list and a tick of the pattern there.
    pub order: u16,
    pub tick: u32,
    pub seconds: f64,
    /// Where in the recording it starts, seconds.
    pub from: f64,
    pub gain: f32,
    /// Seconds.
    pub fade_in: f64,
    pub fade_out: f64,
    /// One that has no sound yet ([`Recording::is_missing`]) is silent.
    pub recording: Arc<Recording>,
}

impl AudioPlayClip {
    fn place(&self) -> (u16, u32) {
        (self.order, self.tick)
    }

    /// Whether it is another by its id and has the same sound at the same place of the song: it
    /// goes on where that one is.
    pub(super) fn goes_on_as(&self, other: &AudioPlayClip) -> bool {
        self.id == other.id
            && self.place() == other.place()
            && self.from == other.from
            && self.has_the_sound_of(other)
    }

    fn has_the_sound_of(&self, other: &AudioPlayClip) -> bool {
        let (a, b) = (&self.recording, &other.recording);
        let same = Arc::ptr_eq(&a.samples, &b.samples) && a.rate == b.rate;
        same && a.channels == b.channels
    }
}

/// A clip as the audio thread reads it.
#[derive(Clone, Debug)]
pub(super) struct Ready {
    pub(super) clip: AudioPlayClip,
    /// Song seconds of its start; `None` where the song never gets to it.
    pub(super) start: Option<f64>,
    pub(super) resampler: Resampler,
    /// The recording's gain times the clip's.
    pub(super) level: f32,
}

impl Ready {
    /// Whether it makes no difference to be this instead of another at the same place of the
    /// same sound.
    pub(super) fn is_heard_as(&self, old: &Ready) -> bool {
        let shape = |r: &Ready| (r.clip.seconds, r.clip.fade_in, r.clip.fade_out, r.level);
        shape(self) == shape(old)
    }
}

/// The clips of a song. See the module docs.
#[derive(Clone, Debug)]
pub struct AudioPlay {
    tracks: Vec<(u8, u8, Vec<Ready>)>,
    times: SongTimes,
    rate: f32,
}

/// A number of a file, held to what it can be.
fn held(x: f64, most: f64) -> f64 {
    if x.is_finite() {
        x.clamp(0.0, most)
    } else {
        0.0
    }
}

impl AudioPlay {
    /// The recordings of `song`, for an output of `rate` frames a second; `None` for a song
    /// without any. `times` are those of the song as it is. **Off the audio thread.**
    pub fn new(song: &NativeSong, times: &SongTimes, rate: f32) -> Option<AudioPlay> {
        let audio = song.audio.as_ref()?;
        Some(AudioPlay::of_audio(audio, times, rate))
    }

    /// The clips that are heard: with the take that was chosen, and without those that are muted.
    pub fn of_audio(audio: &SongAudio, times: &SongTimes, rate: f32) -> AudioPlay {
        let clips = |track: u8| {
            let ours = audio.clips.iter().filter(|c| c.track == track && !c.mute);
            ours.filter(|c| !c.takes.is_empty())
                .filter_map(|clip| {
                    let take = clip.playing();
                    Some(AudioPlayClip {
                        id: clip.id,
                        order: clip.order,
                        tick: clip.tick,
                        seconds: clip.seconds,
                        from: take.from,
                        gain: clip.gain,
                        fade_in: clip.fade_in,
                        fade_out: clip.fade_out,
                        recording: audio.recording(&take.recording)?.clone(),
                    })
                })
                .collect()
        };
        let tracks = audio.tracks.iter().map(|t| AudioPlayTrack {
            track: t.track,
            slot: t.slot,
            clips: clips(t.track),
        });
        AudioPlay::of_tracks(tracks, times.clone(), rate)
    }

    /// Of its parts, as they come over a wire. What is out of bounds is held to them; tracks and
    /// instruments there cannot be are left out.
    pub fn of_tracks(
        tracks: impl IntoIterator<Item = AudioPlayTrack>,
        times: SongTimes,
        rate: f32,
    ) -> AudioPlay {
        let known = |t: &AudioPlayTrack| {
            (t.track as usize) < MAX_TRACKS && (1..=SLOTS).contains(&(t.slot as usize))
        };
        let mut all: Vec<(u8, u8, Vec<Ready>)> = Vec::new();
        for track in tracks.into_iter().filter(known) {
            if all.iter().any(|(t, ..)| *t == track.track) {
                continue;
            }
            let ready = track.clips.into_iter().map(|c| ready(c, &times, rate));
            let mut ready: Vec<Ready> = ready.collect();
            ready.sort_by_key(|r| r.clip.place());
            all.push((track.track, track.slot, ready));
        }
        all.sort_by_key(|(track, ..)| *track);
        AudioPlay {
            tracks: all,
            times,
            rate,
        }
    }

    /// Its parts again.
    pub fn tracks(&self) -> impl Iterator<Item = AudioPlayTrack> + '_ {
        self.tracks
            .iter()
            .map(|(track, slot, clips)| AudioPlayTrack {
                track: *track,
                slot: *slot,
                clips: clips.iter().map(|r| r.clip.clone()).collect(),
            })
    }

    pub fn times(&self) -> &SongTimes {
        &self.times
    }

    /// Frames a second of the output it was made for.
    pub fn rate(&self) -> f32 {
        self.rate
    }

    /// The same clips with other recordings: `find` is asked for each clip's, and one it has
    /// nothing for stays. For a sound that arrives after the song: delivered to the player, the
    /// new block has the clips under way come in where they are by then.
    pub fn with_recordings(
        &self,
        mut find: impl FnMut(&Arc<Recording>) -> Option<Arc<Recording>>,
    ) -> AudioPlay {
        let mut play = self.clone();
        for ready in play.tracks.iter_mut().flat_map(|(.., clips)| clips) {
            if let Some(found) = find(&ready.clip.recording) {
                let mut clip = ready.clip.clone();
                clip.recording = found;
                *ready = self::ready(clip, &play.times, play.rate);
            }
        }
        play
    }

    /// The instrument and the clips of a track.
    pub(super) fn track(&self, track: usize) -> Option<(u8, &[Ready])> {
        let at = self.tracks.iter().find(|(t, ..)| *t as usize == track)?;
        Some((at.1, &at.2))
    }

    /// The clips of a track that start in some ticks of a place of the order list.
    pub(super) fn starting(clips: &[Ready], order: u16, ticks: Range<u32>) -> Range<usize> {
        let place = |tick: u32| clips.partition_point(|r| r.clip.place() < (order, tick));
        place(ticks.start)..place(ticks.end)
    }
}

fn ready(mut clip: AudioPlayClip, times: &SongTimes, rate: f32) -> Ready {
    const LONGEST: f64 = 86_400.0;
    clip.seconds = held(clip.seconds, LONGEST).max(MIN_CLIP_SECONDS);
    clip.from = held(clip.from, LONGEST);
    clip.fade_in = held(clip.fade_in, clip.seconds);
    clip.fade_out = held(clip.fade_out, clip.seconds);
    clip.gain = held(clip.gain as f64, MAX_CLIP_GAIN as f64) as f32;
    let gain = held(clip.recording.gain as f64, f32::MAX as f64) as f32;
    let start = times
        .is_played(clip.order, clip.tick)
        .then(|| times.seconds(clip.order, clip.tick));
    Ready {
        start,
        resampler: Resampler::new(clip.recording.rate, rate as f64),
        level: gain * clip.gain,
        clip,
    }
}

/// The tracks that play recordings, and the instruments that hear them.
pub(super) fn audio_slots(song: &NativeSong) -> impl Iterator<Item = (u8, u8)> + '_ {
    let tracks = song.audio.iter().flat_map(|audio| &audio.tracks);
    let known = |t: &&AudioTrack| (t.track as usize) < MAX_TRACKS;
    tracks.filter(known).map(|t| (t.track, t.slot))
}
