//! The recorded sounds the page gave the worklet, by key, for the songs that name them.
//!
//! A song's file here ([`write_cmod_snapshot`]) and its clips on the wire say which sounds they
//! play ([`Recording::key`]) and do not have them: a minute of stereo is 11 MB, and a song is sent
//! again with every edit. The page sends each sound once, in parts, and says from time to time
//! which it still needs.
//!
//! A sound is taken in a part at a time, in the message handler: `cw_recording_room` says where
//! the part goes, `cw_recording_take` takes it. The room for all of it is asked for with the first
//! part (memory nobody has written to costs next to nothing), and nothing is copied when the last
//! one is there. Until then it does not exist for the songs. A song that was told to play it
//! before it was there gets it the moment it is ([`Followed`](crate::follow::Followed)).
//!
//! [`write_cmod_snapshot`]: cubed_tracker::native::write_cmod_snapshot

use std::sync::Arc;

use cubed_mixer::songs::AudioPlay;
use cubed_tracker::native::audio::{
    MAX_RECORDINGS, MAX_RECORDING_RATE, MAX_RECORDING_SECONDS, MAX_SONG_SAMPLES,
};
use cubed_tracker::native::{NativeSong, Recording};

use crate::{say_error, state};

/// The most samples of all sounds: two songs' worth, as one is sent while another still plays. It
/// is a gigabyte in wasm, whose addresses are read as signed numbers in many a place: they stay
/// good up to two.
const MOST_SAMPLES: usize = 2 * MAX_SONG_SAMPLES;

/// A sound that is there.
struct Sound {
    key: u64,
    channels: u8,
    samples: Arc<Vec<i16>>,
}

/// A sound that is on its way.
struct Arriving {
    key: u64,
    channels: u8,
    /// How many samples it has in all. There is room for them.
    whole: usize,
    samples: Vec<i16>,
}

/// See the module docs.
#[derive(Default)]
pub struct Recordings {
    here: Vec<Sound>,
    arriving: Vec<Arriving>,
    /// Which of `arriving` the next part belongs to, and how many samples it has.
    part: Option<(u64, usize)>,
    /// The keys that the next `cw_forget_recordings` leaves.
    keep: Vec<u64>,
}

impl Recordings {
    /// The sound of a recording that has none, if it is there.
    fn sound_of(&self, recording: &Recording) -> Option<Arc<Vec<i16>>> {
        // (One that is not missing is not asked for its key: that is made of all its samples.)
        if !recording.is_missing() || recording.key() == 0 {
            return None;
        }
        let (key, channels) = (recording.key(), recording.channels);
        let sound = self
            .here
            .iter()
            .find(|s| s.key == key && s.channels == channels)?;
        Some(sound.samples.clone())
    }

    /// Gives a song that was just read the sounds that are there.
    pub fn fill_song(&self, song: &mut NativeSong) {
        let Some(audio) = &mut song.audio else {
            return;
        };
        if !(audio.recordings.iter()).any(|r| self.sound_of(r).is_some()) {
            return;
        }
        for recording in &mut Arc::make_mut(audio).recordings {
            if let Some(samples) = self.sound_of(recording) {
                *recording = Arc::new(recording.with_samples(samples));
            }
        }
    }

    /// Gives a song's clips the sounds that are there; whether any was new to them.
    pub fn fill(&self, play: &mut Arc<AudioPlay>) -> bool {
        let mut found = false;
        let filled = play.with_recordings(|recording| {
            let samples = self.sound_of(recording)?;
            found = true;
            Some(Arc::new(recording.with_samples(samples)))
        });
        if found {
            *play = Arc::new(filled);
        }
        found
    }

    /// Where the samples of the next part of sound `key` go; `None`: nothing is to be written, as
    /// they are there already. All but the last are in frames.
    fn room(
        &mut self,
        key: u64,
        channels: u32,
        frames: u32,
        at: u32,
        count: u32,
    ) -> Result<Option<*mut i16>, String> {
        self.part = None;
        if self.here.iter().any(|s| s.key == key) {
            return Ok(None);
        }
        let most = (MAX_RECORDING_SECONDS * MAX_RECORDING_RATE) as u32;
        if key == 0 || !(1..=2).contains(&channels) || !(1..=most).contains(&frames) {
            return Err(format!("no sound has {frames} frames of {channels}"));
        }
        let per = channels as usize;
        let whole = frames as usize * per;
        let known = self.arriving.iter().position(|a| a.key == key);
        let known = match known {
            Some(i) => i,
            None => {
                let here = self.here.iter().map(|s| s.samples.len());
                let coming = self.arriving.iter().map(|a| a.whole);
                let mut samples = Vec::new();
                // (Twice as many as a song has, for the same reason.)
                let fits = here.len() + coming.len() < 2 * MAX_RECORDINGS
                    && here.sum::<usize>() + coming.sum::<usize>() + whole <= MOST_SAMPLES
                    && samples.try_reserve_exact(whole).is_ok();
                if !fits {
                    return Err(format!("there is no room for its {frames} frames"));
                }
                self.arriving.push(Arriving {
                    key,
                    channels: channels as u8,
                    whole,
                    samples,
                });
                self.arriving.len() - 1
            }
        };
        let sound = &mut self.arriving[known];
        if (sound.channels as usize, sound.whole) != (per, whole) {
            return Err("its parts do not agree on how long it is".to_owned());
        }
        let there = sound.samples.len() / per;
        let (at, count) = (at as usize, count as usize);
        if at < there {
            return Ok(None);
        }
        if at > there {
            return Err(format!("frame {at} came, and it is there up to {there}"));
        }
        if count > (whole - sound.samples.len()) / per {
            return Err(format!("it has more than its {frames} frames"));
        }
        self.part = Some((key, count * per));
        Ok(Some(
            sound
                .samples
                .spare_capacity_mut()
                .as_mut_ptr()
                .cast::<i16>(),
        ))
    }

    /// Takes the part that was written where [`room`](Self::room) said; whether the sound is whole.
    ///
    /// # Safety
    /// All samples of the part have been written there.
    unsafe fn take(&mut self) -> bool {
        let Some((key, count)) = self.part.take() else {
            return false;
        };
        let Some(i) = self.arriving.iter().position(|a| a.key == key) else {
            return false;
        };
        let sound = &mut self.arriving[i];
        let there = sound.samples.len() + count;
        debug_assert!(there <= sound.samples.capacity());
        // SAFETY: `room` found that as many fit, and the caller has written them.
        unsafe { sound.samples.set_len(there) };
        if there < sound.whole {
            return false;
        }
        let sound = self.arriving.swap_remove(i);
        self.here.push(Sound {
            key: sound.key,
            channels: sound.channels,
            samples: Arc::new(sound.samples),
        });
        true
    }

    /// Lets go of all but those of `keep`. (What a song still plays stays until it does not.)
    fn forget(&mut self) {
        let keep = std::mem::take(&mut self.keep);
        self.here.retain(|s| keep.contains(&s.key));
        self.arriving.retain(|a| keep.contains(&a.key));
        self.part = None;
    }
}

fn key_of(low: u32, high: u32) -> u64 {
    (high as u64) << 32 | low as u64
}

/// Room for the next part of the recorded sound with this key (its low and its high 32 bits):
/// `count` frames of `channels` (1 or 2) samples of 16 bits, interleaved, from frame `at` of
/// `frames` in all. The parts come in their order. Write them there, then call
/// `cw_recording_take`. Null if there is nothing to write: with the reason at `cw_error`, or
/// without one (`cw_error_len` 0) as that part, or the whole sound, is there already.
///
/// The first part asks for the memory of all of them. The memory of a wasm module only ever grows:
/// what is forgotten makes room for other sounds and not for the page.
#[no_mangle]
pub extern "C" fn cw_recording_room(
    key_low: u32,
    key_high: u32,
    channels: u32,
    frames: u32,
    at: u32,
    count: u32,
) -> *mut i16 {
    let s = state();
    s.released.clear();
    s.error.clear();
    let key = key_of(key_low, key_high);
    match s.recordings.room(key, channels, frames, at, count) {
        Ok(room) => room.unwrap_or(std::ptr::null_mut()),
        Err(why) => {
            say_error(s, &why);
            std::ptr::null_mut()
        }
    }
}

/// Takes the part that was written at `cw_recording_room`. Returns 1 when the sound is whole with
/// it: songs find it from now on, and those that play and were waiting for it have it.
///
/// # Safety
/// The part was written: as many samples as the last `cw_recording_room` was asked for.
#[no_mangle]
pub unsafe extern "C" fn cw_recording_take() -> u32 {
    let s = state();
    // SAFETY: the caller's word is the same.
    if !unsafe { s.recordings.take() } {
        return 0;
    }
    for followed in s.followed.iter_mut().flatten() {
        followed.recording_came(&s.recordings, &mut s.mixer);
    }
    1
}

/// Says of the next `cw_forget_recordings` that this sound stays. Call it once for each.
#[no_mangle]
pub extern "C" fn cw_keep_recording(key_low: u32, key_high: u32) {
    state().recordings.keep.push(key_of(key_low, key_high));
}

/// Lets go of every recorded sound, whole or on its way, but those that `cw_keep_recording` named
/// since the last call. A song that plays one keeps it until it is told to play something else.
#[no_mangle]
pub extern "C" fn cw_forget_recordings() {
    let s = state();
    s.released.clear();
    s.recordings.forget();
}

/// How many recorded sounds are there, whole.
#[no_mangle]
pub extern "C" fn cw_recording_count() -> u32 {
    state().recordings.here.len() as u32
}
