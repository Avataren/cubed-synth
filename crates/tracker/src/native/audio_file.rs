//! `data.audio` in a file, and the sounds beside it: see [`audio`](super::audio) for its shape.

use std::collections::HashSet;
use std::sync::Arc;

use serde::ser::{Serialize, SerializeMap, SerializeSeq, Serializer};
use serde::Deserialize;
use serde_json::{json, Number, Value};

use super::audio::{
    AudioClip, AudioTrack, Recording, SongAudio, Take, MAX_AUDIO_CLIPS, MAX_CLIP_GAIN,
    MAX_RECORDINGS, MAX_RECORDING_RATE, MAX_RECORDING_SECONDS, MAX_SONG_SAMPLES, MAX_TAKES,
    MIN_CLIP_SECONDS, MIN_RECORDING_RATE,
};
use super::clip::{number, read, Bounded, Item, Kept, Num, Raw, MAX_TICK};
use super::model::{NativeSong, SLOT_COUNT};
use super::program::MAX_TRACKS;
use super::zip::{crc32, Archive, Stored};

/// The folder of the sounds.
const FOLDER: &str = "audio/";
/// The most letters of a recording's id.
const MAX_ID: usize = 32;
/// The most bytes of the name of a recording or a clip.
pub(crate) const MAX_AUDIO_NAME: usize = 200;

/// An `audio` that cannot be read, and the sounds that are in the file with it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct KeptAudio {
    pub json: Kept,
    /// Their names and what they hold.
    pub sounds: Vec<(String, Arc<[u8]>)>,
}

fn entry_name(id: &str) -> String {
    format!("{FOLDER}{id}.flac")
}

// ------------------------------------------------------------------- reading

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AudioIn {
    #[serde(default = "none")]
    tracks: Bounded<TrackIn>,
    #[serde(default = "none")]
    recordings: Bounded<RecordingIn>,
    #[serde(default = "none")]
    clips: Bounded<ClipIn>,
}

fn none<T>() -> Bounded<T> {
    Bounded(Vec::new())
}

#[derive(Deserialize)]
struct TrackIn(Num, Num);

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RecordingIn {
    id: String,
    #[serde(default)]
    name: String,
    rate: Num,
    channels: Num,
    frames: Num,
    gain: Num,
    key: Option<String>,
}

#[derive(Deserialize)]
struct TakeIn(String, Num);

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct ClipIn {
    id: Option<Num>,
    track: Num,
    order: Num,
    tick: Num,
    seconds: Num,
    takes: Bounded<TakeIn>,
    take: Option<Num>,
    gain: Option<Num>,
    fade_in: Option<Num>,
    fade_out: Option<Num>,
    mute: Option<bool>,
    name: Option<String>,
}

impl Item<'_> for TrackIn {
    const MAX: usize = MAX_TRACKS;
    const WHAT: &'static str = "track";
}

impl Item<'_> for RecordingIn {
    const MAX: usize = MAX_RECORDINGS;
    const WHAT: &'static str = "recording";
}

impl Item<'_> for TakeIn {
    const MAX: usize = MAX_TAKES;
    const WHAT: &'static str = "take";
}

impl Item<'_> for ClipIn {
    const MAX: usize = MAX_AUDIO_CLIPS;
    const WHAT: &'static str = "clip";
}

/// A number `min` to `max` (never -0).
fn within(v: &Num, what: &str, min: f64, max: f64) -> Result<f64, String> {
    if (min..=max).contains(&v.0) {
        Ok(v.0 + 0.0)
    } else {
        Err(format!("{what} {} is not {min} to {max}", v.0))
    }
}

fn name_of(name: String) -> Result<String, String> {
    if name.len() > MAX_AUDIO_NAME {
        return Err(format!("a name of more than {MAX_AUDIO_NAME} bytes"));
    }
    Ok(name)
}

/// The song's recorded sound from its JSON text, without the sound.
pub(crate) fn read_audio(text: &str) -> Result<SongAudio, String> {
    let file = read::<AudioIn>(text)?;
    let mut audio = SongAudio::default();
    for t in file.tracks.0 {
        let track = t.0.whole("track", 0, MAX_TRACKS as u32 - 1)? as u8;
        let slot = t.1.whole("instrument", 1, SLOT_COUNT as u32)? as u8;
        if audio.slot_of(track as usize).is_some() {
            return Err(format!("track {track} is there twice"));
        }
        audio.tracks.push(AudioTrack { track, slot });
    }
    let mut ids = HashSet::new();
    for (i, r) in file.recordings.0.into_iter().enumerate() {
        let r = recording_of(r).map_err(|e| format!("recording {i}: {e}"))?;
        if !ids.insert(r.id.clone()) {
            return Err(format!("recording '{}' is there twice", r.id));
        }
        audio.recordings.push(Arc::new(r));
    }
    for (i, c) in file.clips.0.into_iter().enumerate() {
        let clip = clip_of(c).map_err(|e| format!("clip {i}: {e}"))?;
        if audio.slot_of(clip.track as usize).is_none() {
            return Err(format!(
                "clip {i}: track {} plays no recordings",
                clip.track
            ));
        }
        if let Some(t) = clip.takes.iter().find(|t| !ids.contains(&t.recording)) {
            return Err(format!("clip {i}: there is no recording '{}'", t.recording));
        }
        audio.clips.push(clip);
    }
    audio.sort();
    Ok(audio)
}

fn recording_of(r: RecordingIn) -> Result<Recording, String> {
    let plain = |b: u8| b.is_ascii_alphanumeric() || b == b'-' || b == b'_';
    if r.id.is_empty() || r.id.len() > MAX_ID || !r.id.bytes().all(plain) {
        return Err(format!(
            "its id is not 1 to {MAX_ID} letters, digits, '-' and '_'"
        ));
    }
    let rate = within(&r.rate, "rate", MIN_RECORDING_RATE, MAX_RECORDING_RATE)?;
    let most = (MAX_RECORDING_SECONDS * rate) as u32;
    let key = match r.key {
        None => None,
        Some(key) if key.len() == 16 && key.bytes().all(|b| b.is_ascii_hexdigit()) => {
            u64::from_str_radix(&key, 16).ok()
        }
        Some(_) => return Err("its key is not 16 hex digits".to_owned()),
    };
    let frames = r.frames.whole("frames", 1, most)? as u64;
    let channels = r.channels.whole("channels", 1, 2)? as u8;
    let gain = within(&r.gain, "gain", 0.0, 1000.0)? as f32;
    let mut recording = Recording::missing(key.unwrap_or(0), rate, channels, gain, frames);
    recording.name = name_of(r.name)?;
    recording.id = r.id;
    Ok(recording)
}

fn clip_of(c: ClipIn) -> Result<AudioClip, String> {
    let seconds = within(
        &c.seconds,
        "seconds",
        MIN_CLIP_SECONDS,
        MAX_RECORDING_SECONDS,
    )?;
    let mut takes = Vec::with_capacity(c.takes.0.len());
    for TakeIn(recording, from) in c.takes.0 {
        let from = within(&from, "a take's start", 0.0, MAX_RECORDING_SECONDS)?;
        takes.push(Take { recording, from });
    }
    if takes.is_empty() {
        return Err("it has no take".to_owned());
    }
    let take = match c.take {
        None => 0,
        Some(take) => take.whole("take", 0, takes.len() as u32 - 1)? as usize,
    };
    let fade = |v: Option<Num>, what| match v {
        None => Ok(0.0),
        Some(v) => within(&v, what, 0.0, seconds),
    };
    let (fade_in, fade_out) = (fade(c.fade_in, "fadeIn")?, fade(c.fade_out, "fadeOut")?);
    if fade_in + fade_out > seconds * (1.0 + 1e-9) {
        return Err("its fades are longer than the clip".to_owned());
    }
    Ok(AudioClip {
        id: match c.id {
            None => 0,
            Some(id) => id.whole("id", 0, u32::MAX)?,
        },
        track: c.track.whole("track", 0, MAX_TRACKS as u32 - 1)? as u8,
        order: c.order.whole("order", 0, u16::MAX as u32)? as u16,
        tick: c.tick.whole("tick", 0, MAX_TICK)?,
        seconds,
        takes,
        take,
        gain: match c.gain {
            None => 1.0,
            Some(gain) => within(&gain, "gain", 0.0, MAX_CLIP_GAIN as f64)? as f32,
        },
        fade_in,
        fade_out,
        mute: c.mute.unwrap_or(false),
        name: c.name.map(name_of).transpose()?,
    })
}

/// Fills a song that was read from an archive with the sounds beside it.
///
/// Every sound of the file stays in the song as it is packed there, so that saving the song
/// loses none: one that cannot be read, or for which there is no room any more beside the
/// others ([`MAX_SONG_SAMPLES`]), is missing here and goes back into the next file.
pub(crate) fn unpack_sounds(song: &mut NativeSong, archive: &Archive) {
    // (A file whose entries are packed again, or share their bytes, can ask for more than it
    // is long; what any program writes does not.)
    let mut packed_room = archive.len().saturating_add(2 * MAX_SONG_SAMPLES);
    let mut take = |name: &str| {
        let bytes = archive.entry(name, packed_room)?;
        packed_room -= bytes.len();
        Some(bytes)
    };
    if let Some(kept) = &mut song.audio_kept {
        for name in archive.names(FOLDER) {
            if let Some(bytes) = take(name) {
                kept.sounds.push((name.to_owned(), bytes.into()));
            }
        }
    }
    let Some(audio) = &mut song.audio else {
        return;
    };
    let mut room = MAX_SONG_SAMPLES;
    for r in &mut Arc::make_mut(audio).recordings {
        if let Some(packed) = take(&entry_name(&r.id)) {
            let r = Arc::make_mut(r);
            r.unpack(packed, room);
            room -= r.samples.len();
        }
    }
}

// ------------------------------------------------------------------- writing

/// `v` as JSON says it: a whole number without a point.
fn float(v: f64) -> Number {
    if v.fract() == 0.0 && v.abs() < 9.0e15 {
        return Number::from(v as i64);
    }
    Number::from_f64(v).unwrap_or_else(|| Number::from(0))
}

/// `data.audio` as it is written: only the recordings that clips have, each of them and each
/// clip on a line. For a player ([`write_cmod_snapshot`](super::write_cmod_snapshot)) with
/// what it knows them by: the keys of the recordings and the ids of the clips. A song whose
/// sounds are elsewhere ([`write_cmod_apart`](super::write_cmod_apart)) has the keys alone.
pub(crate) struct AudioOut<'a> {
    pub audio: &'a SongAudio,
    pub ids: bool,
    pub keys: bool,
}

impl AudioOut<'_> {
    /// Whether there is anything to write.
    pub fn is_empty(&self) -> bool {
        self.audio.tracks.is_empty() && self.audio.clips.is_empty()
    }

    fn recording(&self, r: &Recording) -> Raw {
        let mut line = format!(
            r#"{{"id":{},"name":{},"rate":{},"channels":{},"frames":{},"gain":{}"#,
            json!(r.id),
            json!(r.name),
            float(r.rate),
            r.channels,
            r.frames,
            number(r.gain)
        );
        // (Whoever has the sound finds it by the key, so a recording that is missing keeps it.)
        if self.keys || r.is_missing() && r.key() != 0 {
            line += &format!(r#","key":"{:016x}""#, r.key());
        }
        Raw(line + "}")
    }

    fn clip(&self, c: &AudioClip) -> Raw {
        let takes = c.takes.iter().map(|t| json!([t.recording, float(t.from)]));
        let mut line = String::from("{");
        if self.ids {
            line += &format!(r#""id":{},"#, c.id);
        }
        line += &format!(
            r#""track":{},"order":{},"tick":{},"seconds":{},"takes":{}"#,
            c.track,
            c.order,
            c.tick,
            float(c.seconds),
            Value::Array(takes.collect())
        );
        let mut put = |key: &str, value: Value| line += &format!(",\"{key}\":{value}");
        if c.take != 0 {
            put("take", c.take.into());
        }
        if c.gain != 1.0 {
            put("gain", number(c.gain).into());
        }
        if c.fade_in != 0.0 {
            put("fadeIn", float(c.fade_in).into());
        }
        if c.fade_out != 0.0 {
            put("fadeOut", float(c.fade_out).into());
        }
        if c.mute {
            put("mute", true.into());
        }
        if let Some(name) = &c.name {
            put("name", name.as_str().into());
        }
        Raw(line + "}")
    }
}

/// A list of what is each on a line of its own.
pub(crate) struct Lines<F>(pub F);

impl<I: Iterator<Item = Raw>, F: Fn() -> I> Serialize for Lines<F> {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let mut seq = s.serialize_seq(None)?;
        for line in (self.0)() {
            seq.serialize_element(&line)?;
        }
        seq.end()
    }
}

impl Serialize for AudioOut<'_> {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let tracks = self.audio.tracks.iter().map(|t| json!([t.track, t.slot]));
        let mut map = s.serialize_map(None)?;
        map.serialize_entry("tracks", &Raw(Value::Array(tracks.collect()).to_string()))?;
        let recordings = || self.audio.used().map(|r| self.recording(r));
        map.serialize_entry("recordings", &Lines(recordings))?;
        let clips = || self.audio.clips.iter().map(|c| self.clip(c));
        map.serialize_entry("clips", &Lines(clips))?;
        map.end()
    }
}

/// Gives the song's missing recordings the sounds that `sound` has for their keys, each a FLAC
/// file. What cannot be read, or is another sound than the key says, or has no room beside the
/// others, is not taken: the recording stays missing and is asked for by its key another time.
pub(crate) fn give_sounds(audio: &mut SongAudio, mut sound: impl FnMut(u64) -> Option<Vec<u8>>) {
    let had: usize = audio.recordings.iter().map(|r| r.samples.len()).sum();
    let mut room = MAX_SONG_SAMPLES.saturating_sub(had);
    for r in &mut audio.recordings {
        if !r.is_missing() || r.key() == 0 {
            continue;
        }
        let Some(packed) = sound(r.key()) else {
            continue;
        };
        let mut given = Recording::clone(r);
        given.unpack(packed, room);
        if !given.is_missing() && given.key() == r.key() {
            room -= given.samples.len();
            *r = Arc::new(given);
        }
    }
}

/// The entries of a song's file behind `song.json`. `apart`: only those of sounds that no key
/// finds again, because they could not be read.
pub(crate) fn sounds<'a>(song: &'a NativeSong, apart: bool) -> Vec<Stored<'a>> {
    if let Some(kept) = &song.audio_kept {
        let entry = |(name, data): &'a (String, Arc<[u8]>)| Stored {
            name: name.clone(),
            data,
            crc: crc32(data),
        };
        return kept.sounds.iter().map(entry).collect();
    }
    let used = song.audio.iter().flat_map(|a| a.used());
    let used = used.filter(|r| !apart || r.is_missing());
    used.filter_map(|r| {
        let packed = r.packing()?;
        Some(Stored {
            name: entry_name(&r.id),
            data: &packed.bytes,
            crc: packed.crc,
        })
    })
    .collect()
}
