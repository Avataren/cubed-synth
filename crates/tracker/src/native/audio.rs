//! Recorded sound in a song: what was sung or played into it, and where on its timeline it is.
//!
//! A [`Recording`] is what came in at the computer's input, dry and never changed. An
//! [`AudioClip`] plays a stretch of one from a place of the song on. Clips lie on the **song's**
//! timeline (a place of the order list and a tick in it), not in a pattern: a pattern that is
//! played twice may have two verses sung over it. A clip lasts seconds, not ticks, and rings
//! over the ends of patterns; nothing is stretched when the tempo changes.
//!
//! A track with clips is an ordinary track whose instrument's patch has an `audio_input` node:
//! what the clips play, and what is heard live, goes into that node and through the rest of the
//! patch, the track's strip and its lanes. So the sound can be changed after it was recorded.
//!
//! In the file (`data.audio`, after `studio`; a song without it reads and writes as before), and
//! beside `song.json` one entry `audio/<id>.flac` for each recording that a clip uses:
//!
//! ```jsonc
//! "audio": {
//!   "tracks": [[3, 5]],                       // [track, instrument]: these tracks play recordings
//!   "recordings": [{"id":"r1","name":"Voice 1","rate":47998.6,"channels":1,"frames":480000,"gain":0.31}],
//!   "clips": [{"track":3,"order":0,"tick":480,"seconds":4.25,"takes":[["r1",0.52],["r1",9.02]],
//!              "take":1,"gain":1.2,"fadeIn":0.01,"fadeOut":0.2,"mute":true,"name":"Verse"}]
//! }
//! ```
//!
//! `take` (0), `gain` (1), the fades (0), `mute` (false) and `name` (none) are written only where
//! they differ from what is in brackets. All or nothing, as in [`clip`](super::clip): an `audio`
//! that is not well formed is kept as text, not played, and written back, and the sounds in the
//! file with it. A sound that is not in the file or damaged there is a recording that
//! [is missing](Recording::is_missing); everything else of the song is as it was.
//!
//! A program that writes a long song after every edit keeps the sounds beside it, each once:
//! [`write_cmod_apart`](super::write_cmod_apart) names each recording by the
//! [`key`](Recording::key) of its sound (`"key":"0f3c…"`, 16 hex digits), and
//! [`give_sounds`](super::NativeSong::give_sounds) puts them back.

use std::collections::HashSet;
use std::sync::{Arc, Mutex, OnceLock, PoisonError, TryLockError};

use cubed_dsp::flac;

use super::zip::{crc32, crc32_joined};

/// The most seconds of a recording.
pub const MAX_RECORDING_SECONDS: f64 = 1800.0;
/// The most recordings of a song, clips of a song, and takes of a clip.
pub const MAX_RECORDINGS: usize = 1024;
pub const MAX_AUDIO_CLIPS: usize = 4096;
pub const MAX_TAKES: usize = 64;
/// The most sound of a song, in samples of 16 bits: a gigabyte, half of it where memory has
/// addresses of 32 bits. What a file has beyond that is not unpacked.
pub const MAX_SONG_SAMPLES: usize = 1 << if usize::BITS > 32 { 29 } else { 28 };
/// The frames a second of a recording.
pub const MIN_RECORDING_RATE: f64 = 1000.0;
pub const MAX_RECORDING_RATE: f64 = 400_000.0;
/// The least a clip lasts, seconds.
pub const MIN_CLIP_SECONDS: f64 = 0.005;
/// The most `gain` of a clip (+18 dB).
pub const MAX_CLIP_GAIN: f32 = 8.0;
/// What every edge of a clip is faded over whatever its fades say, seconds. A clip reads its
/// recording on for as long past its end: where one was split, the end of the first piece and the
/// start of the next add up to the sound that was there.
pub const SEAM_SECONDS: f64 = 0.002;

/// What came in at an input, once.
///
/// It never changes: another sound is another recording ([`Recording::new`],
/// [`Recording::from_frames`]), since what was made of the samples once is kept with them.
#[derive(Clone, Debug, PartialEq)]
pub struct Recording {
    /// `r1`, `r2`, ...: unique in the song, and the name of its entry in the file.
    pub id: String,
    pub name: String,
    /// Frames a second **of the song's clock**: what was measured against it while it was
    /// recorded (47998.6), as two sound cards never quite agree.
    pub rate: f64,
    /// 1 or 2.
    pub channels: u8,
    /// `sample / 32768 * gain` is how loud it came in. The samples are as large as 16 bits
    /// allow, so a quiet input keeps its detail.
    pub gain: f32,
    /// Interleaved. Empty with `frames` over 0: the file has lost it. (A `Vec` within, so that
    /// sound which arrives in parts becomes a recording without a copy.)
    pub samples: Arc<Vec<i16>>,
    pub frames: u64,
    made: Made,
}

/// What is made of a recording when it is first asked for. It says nothing the samples do not.
#[derive(Default)]
struct Made {
    key: OnceLock<u64>,
    /// Set only by who has `packing`.
    packed: OnceLock<Packed>,
    /// What [`Recording::pack_some`] has made so far.
    packing: Mutex<Option<Box<Packing>>>,
}

/// (What is half made stays with the one it was begun for.)
impl Clone for Made {
    fn clone(&self) -> Made {
        Made {
            key: self.key.clone(),
            packed: self.packed.clone(),
            packing: Mutex::default(),
        }
    }
}

/// A recording as a FLAC file.
#[derive(Clone)]
pub(crate) struct Packed {
    pub bytes: Arc<Vec<u8>>,
    pub crc: u32,
}

/// A FLAC file that is being made.
struct Packing {
    encoder: flac::Encoder,
    /// The sum of what is written behind the file's head, so far.
    crc: u32,
    summed: usize,
}

impl Packing {
    fn new(r: &Recording) -> Packing {
        let frames = r.samples.len() / r.channels as usize;
        Packing {
            encoder: flac::Encoder::new(r.channels, r.rate.round() as u32, frames),
            crc: 0,
            summed: flac::Encoder::HEAD,
        }
    }

    /// Takes the next frames of the recording. True when it has all.
    fn go_on(&mut self, r: &Recording, frames: usize) -> bool {
        let left = &r.samples[self.encoder.samples().min(r.samples.len())..];
        let now = frames.saturating_mul(r.channels as usize).min(left.len());
        self.encoder.add(&left[..now]);
        let written = self.encoder.written();
        self.crc = sum_on(self.crc, &written[self.summed..]);
        self.summed = written.len();
        now == left.len()
    }

    fn finish(self) -> Packed {
        let mut bytes = self.encoder.finish();
        bytes.shrink_to_fit();
        let last = sum_on(self.crc, &bytes[self.summed..]);
        let (head, sound) = bytes.split_at(flac::Encoder::HEAD);
        Packed {
            crc: crc32_joined(crc32(head), last, sound.len()),
            bytes: Arc::new(bytes),
        }
    }
}

/// The sum of data that goes on.
fn sum_on(crc: u32, more: &[u8]) -> u32 {
    crc32_joined(crc, crc32(more), more.len())
}

impl PartialEq for Made {
    fn eq(&self, _: &Made) -> bool {
        true
    }
}

impl std::fmt::Debug for Made {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        let packed = self.packed.get().map(|p| p.bytes.len());
        write!(f, "key {:x?}, packed {packed:?}", self.key.get())
    }
}

impl Recording {
    /// A recording of samples as they are, interleaved, without an id: the song that takes it
    /// ([`NativeDoc::add_recording`](super::edit::NativeDoc::add_recording)) gives it one.
    pub fn new(
        name: &str,
        samples: Vec<i16>,
        channels: u8,
        rate: f64,
        gain: f32,
    ) -> Result<Recording, String> {
        if !(1..=2).contains(&channels) {
            return Err(format!("a recording has 1 or 2 channels, not {channels}"));
        }
        if !(MIN_RECORDING_RATE..=MAX_RECORDING_RATE).contains(&rate) {
            return Err(format!(
                "a recording has {MIN_RECORDING_RATE} to {MAX_RECORDING_RATE} frames a second, not {rate}"
            ));
        }
        if !(0.0..=MAX_RECORDING_GAIN).contains(&gain) {
            return Err(format!("the gain of a recording cannot be {gain}"));
        }
        let frames = samples.len() / channels as usize;
        if frames == 0 || frames * channels as usize != samples.len() {
            return Err("a recording has at least one frame, and only whole ones".to_owned());
        }
        if frames as f64 > MAX_RECORDING_SECONDS * rate {
            return Err(format!(
                "a recording lasts at most {} minutes",
                MAX_RECORDING_SECONDS / 60.0
            ));
        }
        Ok(Recording {
            id: String::new(),
            name: name.to_owned(),
            rate,
            channels,
            gain,
            samples: Arc::new(samples),
            frames: frames as u64,
            made: Made::default(),
        })
    }

    /// A recording without its sound, as the wire of a song's audio and a file name it:
    /// [`is_missing`](Self::is_missing), with this [`key`](Self::key) (0: nobody knows it).
    pub fn missing(key: u64, rate: f64, channels: u8, gain: f32, frames: u64) -> Recording {
        let made = Made::default();
        if key != 0 {
            let _ = made.key.set(key);
        }
        Recording {
            id: String::new(),
            name: String::new(),
            rate,
            channels,
            gain,
            samples: Arc::default(),
            frames,
            made,
        }
    }

    /// The same recording with its sound, or as much of it as has come: it keeps its id, name,
    /// length and key, which is not made again.
    pub fn with_samples(&self, samples: Arc<Vec<i16>>) -> Recording {
        let made = Made::default();
        if let Some(&key) = self.made.key.get().filter(|key| **key != 0) {
            let _ = made.key.set(key);
        }
        Recording {
            id: self.id.clone(),
            name: self.name.clone(),
            samples,
            made,
            ..*self
        }
    }

    /// A recording of what came in, interleaved, made as large as 16 bits allow. What was of 16
    /// bits before keeps its very samples.
    pub fn from_frames(
        name: &str,
        frames: &[f32],
        channels: u8,
        rate: f64,
    ) -> Result<Recording, String> {
        let whole = |x: f32| x.fract() == 0.0 && (-32_768.0..=32_767.0).contains(&x);
        let peak = frames.iter().fold(0.0f32, |peak, x| peak.max(x.abs()));
        let (gain, samples) = if peak == 0.0 || frames.iter().all(|x| whole(x * 32_768.0)) {
            // (What is no number counts as silence.)
            (1.0, frames.iter().map(|x| (x * 32_768.0) as i16).collect())
        } else {
            let peak = peak.min(MAX_RECORDING_GAIN / 2.0);
            let scale = 32_767.0 / peak as f64;
            let samples = frames.iter().map(|&x| (x as f64 * scale).round() as i16);
            ((32_768.0 / scale) as f32, samples.collect())
        };
        Recording::new(name, samples, channels, rate, gain)
    }

    pub fn seconds(&self) -> f64 {
        self.frames as f64 / self.rate
    }

    /// The song names it and nobody has it.
    pub fn is_missing(&self) -> bool {
        self.frames > 0 && self.samples.is_empty()
    }

    /// A number for the sound itself, whatever its id and name: a player that has the sound
    /// under it need not be given it again. The one of a recording that is missing is what the
    /// file says, or 0 when nobody knows it.
    pub fn key(&self) -> u64 {
        *self.made.key.get_or_init(|| {
            if self.is_missing() {
                return 0;
            }
            let mut sum = Sum(0x9E37_79B9_7F4A_7C15);
            sum.add(self.rate.to_bits());
            sum.add((self.gain.to_bits() as u64) << 32 | self.channels as u64);
            sum.add(self.frames);
            let (fours, rest) = self.samples.as_chunks::<4>();
            for s in fours {
                sum.add(s.iter().fold(0, |w, &s| w << 16 | s as u16 as u64));
            }
            rest.iter().for_each(|&s| sum.add(s as u16 as u64));
            sum.0.max(1)
        })
    }

    /// The sound as a FLAC file: made when it is first asked for (a minute of it in about 50
    /// milliseconds) and kept, so that a song is saved often without packing it anew. None if
    /// it is missing, unless the file has something there that could not be read.
    pub fn packed(&self) -> Option<&[u8]> {
        self.packing().map(|p| &p.bytes[..])
    }

    /// Goes on making what [`packed`](Self::packed) gives, by at most so many frames, and says
    /// whether it is there: for a program that has only one thread and a picture to draw. The
    /// work is done by blocks of 4096 frames, one whenever there are frames enough for it.
    ///
    /// It never waits: while another thread is at it, it does nothing. `packed` does what is
    /// left. A clone begins anew. A recording that [is missing](Self::is_missing) has nothing to
    /// pack.
    pub fn pack_some(&self, frames: usize) -> bool {
        if self.is_missing() || self.made.packed.get().is_some() {
            return true;
        }
        let mut held = match self.made.packing.try_lock() {
            Ok(held) => held,
            Err(TryLockError::Poisoned(e)) => e.into_inner(),
            Err(TryLockError::WouldBlock) => return self.made.packed.get().is_some(),
        };
        self.pack(&mut held, frames)
    }

    /// (Who has `held` is the only one who packs.)
    fn pack(&self, held: &mut Option<Box<Packing>>, frames: usize) -> bool {
        if self.made.packed.get().is_some() {
            return true;
        }
        let mut packing = held.take().unwrap_or_else(|| Box::new(Packing::new(self)));
        let done = packing.go_on(self, frames);
        if done {
            let _ = self.made.packed.set(packing.finish());
        } else {
            *held = Some(packing);
        }
        done
    }

    pub(crate) fn packing(&self) -> Option<&Packed> {
        if !self.is_missing() && self.made.packed.get().is_none() {
            let held = self.made.packing.lock();
            let mut held = held.unwrap_or_else(PoisonError::into_inner);
            self.pack(&mut held, usize::MAX);
        }
        self.made.packed.get()
    }

    /// Gives a missing recording the sound of its entry in the file, if that can be read and is
    /// of at most `max` samples. What cannot be read is kept for the next file.
    pub(super) fn unpack(&mut self, packed: Vec<u8>, max: usize) {
        let longest = (MAX_RECORDING_SECONDS * self.rate) as usize;
        let sound = flac::decode(&packed, longest.min(max / self.channels as usize)).ok();
        if let Some(sound) = sound.filter(|s| s.channels == self.channels && s.frames() > 0) {
            // (The entry is the sound, whatever the song says of its length.)
            self.frames = sound.frames() as u64;
            self.samples = Arc::new(sound.samples);
            self.made.key = OnceLock::new();
        }
        let packed = Packed {
            crc: crc32(&packed),
            bytes: Arc::new(packed),
        };
        self.made.packed = packed.into();
    }
}

/// The most `gain` of a recording: an input can be over full scale, not this much.
const MAX_RECORDING_GAIN: f32 = 1000.0;

/// A sum over 64 bits at a time in which every bit and its place counts.
struct Sum(u64);

impl Sum {
    fn add(&mut self, word: u64) {
        let mixed = (self.0 ^ word).wrapping_mul(0xFF51_AFD7_ED55_8CCD);
        self.0 = mixed ^ (mixed >> 32);
    }
}

/// One way a clip can sound: a recording from here on, in seconds.
#[derive(Clone, Debug, PartialEq)]
pub struct Take {
    pub recording: String,
    pub from: f64,
}

/// A stretch of a recording on the song's timeline. Equal without its id, as a
/// [`Note`](super::Note).
#[derive(Clone, Debug)]
pub struct AudioClip {
    /// Unique in the song, given on load, never in the file.
    pub id: u32,
    pub track: u8,
    /// A place of the order list, and a tick of the pattern there.
    pub order: u16,
    pub tick: u32,
    pub seconds: f64,
    /// At least one; `take` is the one that is heard.
    pub takes: Vec<Take>,
    pub take: usize,
    pub gain: f32,
    /// Seconds, both within the clip.
    pub fade_in: f64,
    pub fade_out: f64,
    pub mute: bool,
    pub name: Option<String>,
}

impl PartialEq for AudioClip {
    fn eq(&self, o: &AudioClip) -> bool {
        (self.track, self.order, self.tick, self.seconds) == (o.track, o.order, o.tick, o.seconds)
            && (self.take, self.gain, self.mute) == (o.take, o.gain, o.mute)
            && (self.fade_in, self.fade_out) == (o.fade_in, o.fade_out)
            && self.takes == o.takes
            && self.name == o.name
    }
}

/// How loud a fade is, 0 to 1, where this part of it is over (0 to 1): a quarter of a sine, so
/// that two clips that cross are as loud together as each is alone. A fade out is the same from
/// its end.
pub fn fade_level(part: f64) -> f64 {
    (part.clamp(0.0, 1.0) * std::f64::consts::FRAC_PI_2).sin()
}

impl AudioClip {
    /// What is heard of it.
    pub fn playing(&self) -> &Take {
        &self.takes[self.take.min(self.takes.len() - 1)]
    }
}

/// A track that plays recordings, and the instrument (1-130) they go through.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AudioTrack {
    pub track: u8,
    pub slot: u8,
}

/// Everything recorded in a song. Replaced whole by an edit, behind an `Arc`; the recordings are
/// shared, so that costs no sound. Equal without its `rev`.
#[derive(Clone, Debug, Default)]
pub struct SongAudio {
    /// By track, each once.
    pub tracks: Vec<AudioTrack>,
    pub recordings: Vec<Arc<Recording>>,
    /// By track, then by place.
    pub clips: Vec<AudioClip>,
    /// Belongs to the content: equal `rev`, equal content.
    pub rev: u64,
}

impl PartialEq for SongAudio {
    fn eq(&self, o: &SongAudio) -> bool {
        self.tracks == o.tracks && self.clips == o.clips && self.recordings == o.recordings
    }
}

impl SongAudio {
    pub fn is_empty(&self) -> bool {
        self.tracks.is_empty() && self.recordings.is_empty() && self.clips.is_empty()
    }

    pub fn recording(&self, id: &str) -> Option<&Arc<Recording>> {
        self.recordings.iter().find(|r| r.id == id)
    }

    pub fn slot_of(&self, track: usize) -> Option<u8> {
        let found = self.tracks.iter().find(|t| t.track as usize == track);
        found.map(|t| t.slot)
    }

    /// The recordings that a clip has as one of its takes: those a file holds.
    pub fn used(&self) -> impl Iterator<Item = &Arc<Recording>> {
        let takes = self.clips.iter().flat_map(|c| &c.takes);
        let used: HashSet<&str> = takes.map(|t| &t.recording[..]).collect();
        let all = self.recordings.iter();
        all.filter(move |r| used.contains(&r.id[..]))
    }

    /// The samples of all recordings that are there.
    pub fn samples(&self) -> usize {
        self.recordings.iter().map(|r| r.samples.len()).sum()
    }

    /// Puts tracks and clips in their order; clips at the same place stay as they are.
    pub(crate) fn sort(&mut self) {
        self.tracks.sort_by_key(|t| t.track);
        self.clips.sort_by_key(|c| (c.track, c.order, c.tick));
    }
}
