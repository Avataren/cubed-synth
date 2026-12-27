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
//! that is not well formed is kept as text, not played, and written back.

use std::sync::Arc;

/// The most seconds of a recording.
pub const MAX_RECORDING_SECONDS: f64 = 1800.0;
/// The most recordings of a song, clips of a song, and takes of a clip.
pub const MAX_RECORDINGS: usize = 1024;
pub const MAX_AUDIO_CLIPS: usize = 4096;
pub const MAX_TAKES: usize = 64;
/// The least a clip lasts, seconds.
pub const MIN_CLIP_SECONDS: f64 = 0.005;
/// The most `gain` of a clip (+18 dB).
pub const MAX_CLIP_GAIN: f32 = 8.0;
/// What every edge of a clip is faded over whatever its fades say, seconds. A clip reads its
/// recording on for as long past its end: where one was split, the end of the first piece and the
/// start of the next add up to the sound that was there.
pub const SEAM_SECONDS: f64 = 0.002;

/// What came in at an input, once.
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
    /// Interleaved. Empty with `frames` over 0: the file has lost it.
    pub samples: Arc<[i16]>,
    pub frames: u64,
}

impl Recording {
    pub fn seconds(&self) -> f64 {
        self.frames as f64 / self.rate
    }

    /// The song names it and nobody has it.
    pub fn is_missing(&self) -> bool {
        self.frames > 0 && self.samples.is_empty()
    }
}

/// One way a clip can sound: a recording from here on, in seconds.
#[derive(Clone, Debug, PartialEq)]
pub struct Take {
    pub recording: String,
    pub from: f64,
}

/// A stretch of a recording on the song's timeline.
#[derive(Clone, Debug, PartialEq)]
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
/// shared, so that costs no sound.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SongAudio {
    /// By track, each once.
    pub tracks: Vec<AudioTrack>,
    pub recordings: Vec<Arc<Recording>>,
    /// By track, then by place.
    pub clips: Vec<AudioClip>,
    /// Belongs to the content: equal `rev`, equal content.
    pub rev: u64,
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
}
