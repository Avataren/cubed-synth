//! Songs that a worker of the page plays ahead of the sound: the exports `js/ahead-worklet.js` calls.
//!
//! The worker runs this same module and its processor, as fast as it goes. Each song has a stream
//! here, by a number of its own (a source slot can hold the next song while the last one still
//! plays): a [`Queue`] of chunks, which a prepared source plays into the mixer.
//!
//! 1. `cw_prepare_ahead` opens a stream and prepares its source in a slot, for the host's
//!    `PlaySource`. `cw_ahead_out` holds what the worker is to be told first: to play the song.
//! 2. A chunk that comes from the worker is written at `cw_ahead_room` and taken with
//!    `cw_ahead_push`.
//! 3. After each `cw_apply`: what the host told the songs is in `cw_ahead_out`, to be sent on with
//!    the number `cw_ahead_epoch` that the chunks made after it bear.
//! 4. After each `cw_process`: `cw_ahead_step` says how many chunks were played to their end (the
//!    worker makes as many new ones), or that the voice is gone; then `cw_ahead_close`, in a message
//!    handler.

mod queue;

use std::sync::{Arc, Mutex, MutexGuard};

use cubed_mixer::{wire, BusId, Command, PlaySource, SourceId};

use crate::{forget_song, state, State};
use queue::{AheadSource, Queue, WORKER_VOICE};

/// What `cw_ahead_step` returns for a stream that nobody plays any more.
pub const GONE: u32 = u32::MAX;

struct Stream {
    id: u32,
    queue: Arc<Mutex<Queue>>,
}

/// The streams that are open.
#[derive(Default)]
pub struct Streams {
    open: Vec<Stream>,
    last_id: u32,
}

impl Streams {
    fn get(&self, id: u32) -> Option<MutexGuard<'_, Queue>> {
        let stream = self.open.iter().find(|s| s.id == id)?;
        stream.queue.try_lock().ok()
    }
}

fn with<R>(id: u32, otherwise: R, ask: impl FnOnce(&mut Queue) -> R) -> R {
    match state().ahead.get(id) {
        Some(mut queue) => ask(&mut queue),
        None => otherwise,
    }
}

/// Prepares source `source` to play a song that comes in chunks of `chunk` frames, of which at most
/// `chunks` wait, and which starts to sound when `prime` of them are there. Returns the stream's
/// number, or 0 with the reason at `cw_error`.
#[no_mangle]
pub extern "C" fn cw_prepare_ahead(source: u32, chunk: u32, chunks: u32, prime: u32) -> u32 {
    let s = state();
    s.released.clear();
    s.error.clear();
    if source as usize >= s.songs.len() || chunk == 0 || chunks == 0 {
        s.error.extend(b"no such source slot, or no chunks");
        return 0;
    }
    forget_song(s, source);
    let rate = s.mixer.config().sample_rate;
    let mut queue = Queue::new(rate, chunk as usize, chunks as usize, prime as usize);
    // The worker's mixer has the song alone, at full level in its master bus: what comes out is the
    // song's own sound.
    let play = PlaySource::new(WORKER_VOICE, SourceId(0), BusId(0));
    wire::encode(&Command::PlaySource(play), queue.out_mut());
    let queue = Arc::new(Mutex::new(queue));
    open(s, source, queue)
}

fn open(s: &mut State, source: u32, queue: Arc<Mutex<Queue>>) -> u32 {
    s.mixer.apply(Command::PrepareSource(
        SourceId(source),
        Box::new(AheadSource(queue.clone())),
    ));
    // (Never 0, nor what stands for a stream that is gone.)
    s.ahead.last_id = s.ahead.last_id % (GONE - 1) + 1;
    let id = s.ahead.last_id;
    s.ahead.open.push(Stream { id, queue });
    id
}

/// Lets go of stream `id`.
#[no_mangle]
pub extern "C" fn cw_ahead_close(id: u32) {
    let s = state();
    s.released.clear();
    s.ahead.open.retain(|stream| stream.id != id);
}

/// No chunk will come any more for stream `id`: it fades out and its voice ends.
#[no_mangle]
pub extern "C" fn cw_ahead_finish(id: u32) {
    with(id, (), Queue::finish);
}

/// Where the next chunk of `epoch` goes: its left frames, then its right ones. Null for a chunk that
/// is not wanted: the song was moved since it was made.
#[no_mangle]
pub extern "C" fn cw_ahead_room(id: u32, epoch: u32) -> *mut f32 {
    with(id, std::ptr::null_mut(), |queue| {
        queue
            .room(epoch)
            .map_or(std::ptr::null_mut(), <[f32]>::as_mut_ptr)
    })
}

/// Where the song's beat over the chunk goes that is taken next: what `cw_beat` said after each 128
/// frames of it. (A chunk without one leaves what follows the tempo to the host's own.)
#[no_mangle]
pub extern "C" fn cw_ahead_beats(id: u32) -> *mut f64 {
    with(id, std::ptr::null_mut(), |queue| queue.beats().as_mut_ptr())
}

/// Takes the chunk that was written at `cw_ahead_room`. `flags`: 1 the song ended in it, 2 nothing
/// sounds any more and none follows until the song is told something, 4 the song plays, 8 it took more
/// than half as long to make as it plays.
#[no_mangle]
pub extern "C" fn cw_ahead_push(id: u32, flags: u32) {
    with(id, (), |queue| queue.push(flags as u8));
}

/// After each `cw_process`: how many chunks were played to their end since the last call, or
/// `u32::MAX` when nobody plays the stream any more. Allocates and frees nothing.
#[no_mangle]
pub extern "C" fn cw_ahead_step(id: u32) -> u32 {
    let Some(stream) = state().ahead.open.iter().find(|s| s.id == id) else {
        return GONE;
    };
    // (Its source was dropped without a voice: another was prepared in the slot.)
    if Arc::strong_count(&stream.queue) == 1 {
        return GONE;
    }
    let Ok(mut queue) = stream.queue.try_lock() else {
        return GONE;
    };
    if queue.is_gone() {
        return GONE;
    }
    queue.take_played()
}

/// 1 once a voice plays the stream.
#[no_mangle]
pub extern "C" fn cw_ahead_started(id: u32) -> u32 {
    with(id, 0, |queue| queue.is_started() as u32)
}

/// Frames heard since the song started, or since it was last moved.
#[no_mangle]
pub extern "C" fn cw_ahead_heard(id: u32) -> f64 {
    with(id, 0.0, |queue| queue.heard() as f64)
}

/// The number that chunks bear which are made from now on: it changes when the song is moved.
#[no_mangle]
pub extern "C" fn cw_ahead_epoch(id: u32) -> u32 {
    with(id, 0, |queue| queue.epoch())
}

/// 1 while the song is stopped here.
#[no_mangle]
pub extern "C" fn cw_ahead_held(id: u32) -> u32 {
    with(id, 0, |queue| queue.is_held() as u32)
}

/// The commands for the worker (`cw_ahead_out_len` bytes), until `cw_ahead_sent`.
#[no_mangle]
pub extern "C" fn cw_ahead_out(id: u32) -> *const u8 {
    with(id, std::ptr::null(), |queue| queue.out().as_ptr())
}

#[no_mangle]
pub extern "C" fn cw_ahead_out_len(id: u32) -> u32 {
    with(id, 0, |queue| queue.out().len() as u32)
}

/// The commands were sent. Returns 1 if the worker is to throw away what still rings when it has
/// followed them: the song had been stopped, and was moved.
#[no_mangle]
pub extern "C" fn cw_ahead_sent(id: u32) -> u32 {
    with(id, 0, |queue| {
        let drain = queue.drain();
        queue.sent();
        drain as u32
    })
}

/// Frames made and not heard yet.
#[no_mangle]
pub extern "C" fn cw_ahead_queued(id: u32) -> u32 {
    with(id, 0, |queue| queue.queued() as u32)
}

/// The least there were since the last call.
#[no_mangle]
pub extern "C" fn cw_ahead_least(id: u32) -> u32 {
    with(id, 0, |queue| queue.take_least() as u32)
}

/// How often the queue ran dry while the song played.
#[no_mangle]
pub extern "C" fn cw_ahead_misses(id: u32) -> u32 {
    with(id, 0, |queue| queue.misses())
}
