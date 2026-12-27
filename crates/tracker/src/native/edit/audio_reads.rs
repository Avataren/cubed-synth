//! What a view and a host read of the recorded sound: where it is in the song's time, its JSON,
//! its counts, and what is wrong with it.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use serde_json::{json, Value};

use super::NativeDoc;
use crate::native::{Number, SongAudio, SongTimes};

/// The times of the song and what they were made from.
#[derive(Debug)]
pub(crate) struct Times {
    patterns: Vec<u64>,
    sequence: Vec<String>,
    bpm: Number,
    speed: u32,
    times: Arc<SongTimes>,
}

impl NativeDoc {
    /// When each place of the song is played. Made again when a pattern, the order list, the
    /// tempo or the speed has changed.
    pub fn times(&self) -> Arc<SongTimes> {
        let mut held = self.times.borrow_mut();
        let song = &self.song;
        if let Some(t) = &*held {
            if t.patterns == self.pattern_revs
                && t.sequence == song.sequence
                && t.bpm == song.bpm
                && t.speed == song.initial_speed
            {
                return t.times.clone();
            }
        }
        let times = Arc::new(SongTimes::new(song));
        *held = Some(Times {
            patterns: self.pattern_revs.clone(),
            sequence: song.sequence.clone(),
            bpm: song.bpm.clone(),
            speed: song.initial_speed,
            times: times.clone(),
        });
        times
    }

    /// The recorded sound for a view of the song's timeline: `{"rev", "tracks": [{"channel",
    /// "instrument"}], "recordings": [{"id", "name", "seconds", "rate", "channels", "used" (by
    /// how many clips), "missing"}], "clips": [{"id", "channel", "order", "tick", "start" and
    /// "ticks" (where it is and how wide, in ticks of the whole song), "seconds",
    /// "start_seconds", "played" (whether the song gets to its place), "takes": [{"recording",
    /// "from"}], "take" (from 0), "gain", "fade_in", "fade_out", "mute", "name"}]}`.
    pub fn audio_view(&self) -> Value {
        let empty = SongAudio::default();
        let audio = self.audio().map_or(&empty, |a| &**a);
        let times = self.times();
        let mut used: HashMap<&str, usize> = HashMap::new();
        for c in &audio.clips {
            let of_clip: HashSet<&str> = c.takes.iter().map(|t| &t.recording[..]).collect();
            for id in of_clip {
                *used.entry(id).or_default() += 1;
            }
        }
        let tracks = audio.tracks.iter();
        let tracks = tracks.map(|t| json!({"channel": t.track, "instrument": t.slot}));
        let recordings = audio.recordings.iter().map(|r| {
            json!({
                "id": r.id,
                "name": r.name,
                "seconds": r.seconds(),
                "rate": r.rate,
                "channels": r.channels,
                "used": used.get(&r.id[..]).copied().unwrap_or(0),
                "missing": r.is_missing(),
            })
        });
        let clips = audio.clips.iter().map(|c| {
            let takes = c.takes.iter();
            let takes = takes.map(|t| json!({"recording": t.recording, "from": t.from}));
            json!({
                "id": c.id,
                "channel": c.track,
                "order": c.order,
                "tick": c.tick,
                "start": times.song_tick(c.order, c.tick),
                "ticks": times.ticks_of(c.order, c.tick, c.seconds),
                "seconds": c.seconds,
                "start_seconds": times.seconds(c.order, c.tick),
                "played": times.is_played(c.order, c.tick),
                "takes": takes.collect::<Vec<_>>(),
                "take": c.take,
                "gain": c.gain,
                "fade_in": c.fade_in,
                "fade_out": c.fade_out,
                "mute": c.mute,
                "name": c.name,
            })
        });
        json!({
            "rev": audio.rev,
            "tracks": tracks.collect::<Vec<_>>(),
            "recordings": recordings.collect::<Vec<_>>(),
            "clips": clips.collect::<Vec<_>>(),
        })
    }

    pub(super) fn audio_info(&self) -> Value {
        let empty = SongAudio::default();
        let audio = self.audio().map_or(&empty, |a| &**a);
        json!({
            "tracks": audio.tracks.len(),
            "clips": audio.clips.len(),
            "recordings": audio.recordings.len(),
            "unused": audio.recordings.len() - audio.used().count(),
            "missing": audio.recordings.iter().filter(|r| r.is_missing()).count(),
            "bytes": 2 * audio.samples(),
        })
    }

    /// What is wrong with the recorded sound, for `validate`.
    pub(super) fn audio_problems(&self) -> Vec<String> {
        let mut out = Vec::new();
        if let Some(why) = self.song.kept_audio().and_then(|k| k.why()) {
            out.push(format!(
                "the song's recorded sound cannot be read ({why}) and is kept but not played"
            ));
        }
        let Some(audio) = self.audio() else {
            return out;
        };
        for t in &audio.tracks {
            let index = self.song.slot_index(t.slot as u32);
            let place = format!("track {}: its recordings go through", t.track);
            if !index.is_some_and(|i| self.song.slots[i].is_filled()) {
                out.push(format!("{place} instrument {}, an empty slot", t.slot));
            } else if index.is_some_and(|i| !self.hears_input(i)) {
                out.push(format!(
                    "{place} instrument {}, which has no audio input (they are not heard)",
                    t.slot
                ));
            }
        }
        for r in audio.used().filter(|r| r.is_missing()) {
            out.push(format!(
                "the sound of the recording '{}' ({}) is not there: its clips are silent",
                r.name, r.id
            ));
        }
        let times = self.times();
        for c in &audio.clips {
            if !times.is_played(c.order, c.tick) {
                out.push(format!(
                    "the recorded clip at order {}, tick {} of track {} starts where the song does not get to: it is silent",
                    c.order, c.tick, c.track
                ));
            }
        }
        out
    }
}
