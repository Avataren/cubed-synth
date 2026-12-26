//! The chunks of a song that a worker made ahead of the sound, and the source that plays them.
//!
//! The song is played by a synth in the worker, some time ahead of what is heard. What the audio
//! thread has of it is this queue, a voice of the mixer like any other: its bus, inserts, ducking and
//! gain act on it at once. What the host tells the song itself goes on to the worker (`out`), and is
//! heard when the chunks made after it come up. Three things cannot wait for that:
//!
//! * **Stop** fades out in [`STOP_FADE`] and holds the queue where the song was heard; **Play** goes
//!   on from there. The worker is told nothing: it waits because nothing is taken from the queue.
//! * **A seek** fades out in [`SEEK_FADE`] and empties the queue. It gives the song's sound another
//!   number (`epoch`), and chunks that still come with the old one are thrown away. The first of the
//!   new ones begins with what still rings in the worker, faded in there.
//! * **A queue that runs dry** is a miss: the last [`DRY_FADE`] is played backwards and fading, so
//!   that the sound does not break off, and the song goes on when `prime` chunks are there again.
//!
//! A song starts, and goes on, with `prime` chunks if the last of them was made quickly. While they
//! are [`SLOW`] it waits for more, up to half of what the queue holds or [`SLOW_START`].

use std::sync::{Arc, Mutex};

use cubed_dsp::beat::{Beat, BEAT_WORDS};
use cubed_mixer::{wire, Command, SongControl, Source, SourceEvent, VoiceId};

/// The voice that plays the song in the worker's own mixer.
pub const WORKER_VOICE: VoiceId = VoiceId(1);

/// Of a chunk: the song's voice ended in it, and nothing follows.
pub const ENDED: u8 = 1;
/// Of a chunk: the song does not play and nothing sounds; no more follow until the song is told
/// something.
pub const IDLE: u8 = 2;
/// Of a chunk: the song's transport ran when it was made.
pub const PLAYING: u8 = 4;
/// Of a chunk: it took more than half as long to make as it plays. A song starts slowly: its code is
/// not compiled at its best yet, and its notes begin together.
pub const SLOW: u8 = 8;

/// Seconds.
const STOP_FADE: f32 = 0.04;
const SEEK_FADE: f32 = 0.02;
const DRY_FADE: f32 = 0.002;
/// How a song comes back after a stop or a miss.
const FADE_IN: f32 = 0.005;
/// The most sound a song waits for while its worker is slow.
const SLOW_START: f32 = 0.171;

/// Frames that the worker makes at a time.
const QUANTUM: usize = 128;
/// Room for the commands of a message to the worker.
const OUT_BYTES: usize = 4096;

/// The frames themselves.
struct Ring {
    /// Frames in a chunk, and chunks there is room for.
    chunk: usize,
    slots: usize,
    /// Each slot: a chunk's left frames, then its right ones.
    frames: Box<[f32]>,
    flags: Box<[u8]>,
    /// The song's beat over each, if it said one.
    beats: Box<[Option<Beat>]>,
    /// Frames read and written since the song was opened. `write` is always at the start of a slot.
    read: u64,
    write: u64,
}

impl Ring {
    fn queued(&self) -> usize {
        (self.write - self.read) as usize
    }

    fn slot_of(&self, frame: u64) -> usize {
        (frame / self.chunk as u64 % self.slots as u64) as usize
    }

    /// Frame `at`, which was written and not overwritten yet.
    fn frame(&self, at: u64) -> (f32, f32) {
        let base = self.slot_of(at) * self.chunk * 2 + (at % self.chunk as u64) as usize;
        (self.frames[base], self.frames[base + self.chunk])
    }

    /// The song's beat from the next frame to the end of its chunk.
    fn beat(&self) -> Option<Beat> {
        let into = self.read % self.chunk as u64;
        let beat = self.beats[self.slot_of(self.read)]?;
        Some(beat.after(into as usize))
    }

    /// Takes as many frames as there are, up to the end of a chunk. Returns how many, and the flags
    /// of the chunk if that was the end of it.
    fn take(&mut self, left: &mut [f32], right: &mut [f32]) -> (usize, Option<u8>) {
        let slot = self.slot_of(self.read);
        let into = (self.read % self.chunk as u64) as usize;
        let n = left.len().min(self.chunk - into).min(self.queued());
        let from = slot * self.chunk * 2 + into;
        left[..n].copy_from_slice(&self.frames[from..from + n]);
        let from = from + self.chunk;
        right[..n].copy_from_slice(&self.frames[from..from + n]);
        self.read += n as u64;
        (n, (into + n == self.chunk).then_some(self.flags[slot]))
    }
}

/// The end of a sound that is over: it goes on, fading, beneath what follows.
struct Tail {
    left: Box<[f32]>,
    right: Box<[f32]>,
    at: usize,
    len: usize,
}

impl Tail {
    fn new(frames: usize) -> Tail {
        Tail {
            left: vec![0.0; frames].into(),
            right: vec![0.0; frames].into(),
            at: 0,
            len: 0,
        }
    }

    /// Fades out over `n` frames of `sound`, on top of what is left of an earlier tail.
    fn add(&mut self, n: usize, sound: impl Fn(usize) -> (f32, f32)) {
        let n = n.min(self.left.len());
        let rest = self.len - self.at;
        for side in [&mut self.left, &mut self.right] {
            side.copy_within(self.at..self.len, 0);
            side[rest..].fill(0.0);
        }
        for i in 0..n {
            let phase = std::f32::consts::PI * (i + 1) as f32 / (n + 1) as f32;
            let gain = 0.5 + 0.5 * phase.cos();
            let (l, r) = sound(i);
            self.left[i] += l * gain;
            self.right[i] += r * gain;
        }
        self.at = 0;
        self.len = rest.max(n);
    }

    fn mix(&mut self, left: &mut [f32], right: &mut [f32]) {
        let n = left.len().min(self.len - self.at);
        let from = self.at..self.at + n;
        for (o, x) in left.iter_mut().zip(&self.left[from.clone()]) {
            *o += x;
        }
        for (o, x) in right.iter_mut().zip(&self.right[from]) {
            *o += x;
        }
        self.at += n;
    }

    fn is_over(&self) -> bool {
        self.at >= self.len
    }
}

/// How long the fades are, in frames.
struct Fades {
    stop: usize,
    seek: usize,
    dry: usize,
    into: usize,
}

pub struct Queue {
    ring: Ring,
    /// Where the sound of this `epoch` starts.
    start: u64,
    epoch: u32,
    /// Frames that must be there before the song starts, or starts again; and if they come slowly.
    prime: usize,
    slow_prime: usize,
    /// It waits for them.
    waiting: bool,
    /// Stopped: nothing is taken from the queue.
    held: bool,
    /// Whether the song's transport ran at what is heard now.
    playing: bool,
    /// No chunk will come any more.
    closed: bool,
    /// Of the last chunk that came.
    ended: bool,
    idle: bool,
    slow: bool,
    fades: Fades,
    /// Frames left of the fade a song comes back with.
    fade_in: usize,
    tail: Tail,
    /// Chunks played to their end since the last [`take_played`](Self::take_played).
    played: u32,
    /// The voice was rendered: ever, and since the last [`is_gone`](Self::is_gone).
    started: bool,
    touched: bool,
    misses: u32,
    /// The least frames in the queue when a block was taken from it.
    least: usize,
    /// What the worker is to be told (`cubed_mixer::wire` commands).
    out: Vec<u8>,
    rate: f32,
    /// The beat over the chunk that comes next, as [`beats`](Self::beats) is given it, and
    /// whether it was.
    words: Box<[f64]>,
    told: bool,
    /// The song's beat over the frames that were rendered last.
    beat: Option<Beat>,
    /// The song was stopped and then moved: what still rings of it in the worker is not for here.
    drain: bool,
}

impl Queue {
    /// Room for `slots` chunks of `chunk` frames, of which `prime` start the sound. Allocates.
    pub fn new(rate: f32, chunk: usize, slots: usize, prime: usize) -> Queue {
        let frames = |seconds: f32| ((seconds * rate) as usize).max(1);
        let (chunk, slots) = (chunk.max(1), slots.max(1));
        let prime = prime.clamp(1, slots) * chunk;
        Queue {
            ring: Ring {
                chunk,
                slots,
                frames: vec![0.0; slots * chunk * 2].into(),
                flags: vec![0; slots].into(),
                beats: vec![None; slots].into(),
                read: 0,
                write: 0,
            },
            start: 0,
            epoch: 0,
            prime,
            slow_prime: (slots * chunk / 2).min(frames(SLOW_START)).max(prime),
            waiting: true,
            held: false,
            playing: false,
            closed: false,
            ended: false,
            idle: false,
            slow: false,
            fades: Fades {
                stop: frames(STOP_FADE),
                seek: frames(SEEK_FADE),
                dry: frames(DRY_FADE),
                into: frames(FADE_IN),
            },
            fade_in: 0,
            tail: Tail::new(frames(STOP_FADE)),
            played: 0,
            started: false,
            touched: false,
            misses: 0,
            least: usize::MAX,
            out: Vec::with_capacity(OUT_BYTES),
            rate,
            words: vec![0.0; chunk.div_ceil(QUANTUM) * BEAT_WORDS].into(),
            told: false,
            beat: None,
            drain: false,
        }
    }

    // ---- the worker's side ----

    pub fn epoch(&self) -> u32 {
        self.epoch
    }

    /// Where the next chunk of `epoch` goes, its left frames and then its right ones. `None` if it is
    /// late (the song was moved or finished since it was made) or there is no room.
    pub fn room(&mut self, epoch: u32) -> Option<&mut [f32]> {
        let ring = &mut self.ring;
        let full = ring.queued() + ring.chunk > ring.slots * ring.chunk;
        if self.closed || epoch != self.epoch || full {
            return None;
        }
        let at = ring.slot_of(ring.write) * ring.chunk * 2;
        Some(&mut ring.frames[at..at + ring.chunk * 2])
    }

    /// Where the beat over the chunk goes that is pushed next: `Beat::to_words` of every quantum.
    pub fn beats(&mut self) -> &mut [f64] {
        self.told = true;
        &mut self.words
    }

    /// The chunk was written to [`room`](Self::room).
    pub fn push(&mut self, flags: u8) {
        let slot = self.ring.slot_of(self.ring.write);
        self.ring.flags[slot] = flags;
        let quanta = self.words.as_chunks::<BEAT_WORDS>().0.iter();
        let beats = quanta.map(|words| Beat::from_words(words, self.rate));
        let whole = beats.enumerate().reduce(|(_, beat), (i, next)| {
            let joined = beat.and_then(i * QUANTUM, next);
            (i, joined)
        });
        let told = std::mem::take(&mut self.told);
        self.ring.beats[slot] = whole.filter(|_| told).map(|(_, beat)| beat);
        // Before it is heard it has a tempo already.
        let bpm = self.ring.beats[slot].map(|beat| beat.bpm(0));
        self.beat = (self.beat).or(bpm.map(|bpm| Beat::standing(bpm, self.rate)));
        self.ring.write += self.ring.chunk as u64;
        self.ended = flags & ENDED != 0;
        self.idle = flags & IDLE != 0;
        self.slow = flags & SLOW != 0;
    }

    /// No chunk will come any more: the song could not be built, or its worker is gone. Unless its end
    /// is here already, it fades out as for a stop and its voice ends.
    pub fn finish(&mut self) {
        self.closed = true;
        if !self.ended {
            self.cut();
        }
    }

    fn cut(&mut self) {
        self.leave(self.fades.stop);
        self.ring.read = self.ring.write;
        self.waiting = true;
        self.held = false;
        self.ended = true;
    }

    /// What is to be sent to the worker; [`sent`](Self::sent) clears it.
    pub fn out(&self) -> &[u8] {
        &self.out
    }

    pub fn out_mut(&mut self) -> &mut Vec<u8> {
        &mut self.out
    }

    /// Whether what still rings in the worker is to be thrown away: the song was stopped when it was
    /// moved, and it rang out here long ago.
    pub fn drain(&self) -> bool {
        self.drain
    }

    pub fn sent(&mut self) {
        self.out.clear();
        self.drain = false;
    }

    // ---- the host's side ----

    /// How many chunks were played to their end since the last call.
    pub fn take_played(&mut self) -> u32 {
        std::mem::take(&mut self.played)
    }

    /// Whether the voice that played this has ended. Ask once after each block of the mixer.
    pub fn is_gone(&mut self) -> bool {
        self.started && !std::mem::take(&mut self.touched)
    }

    /// Whether a voice plays this, or did.
    pub fn is_started(&self) -> bool {
        self.started
    }

    /// Frames of this epoch that were heard.
    pub fn heard(&self) -> u64 {
        self.ring.read - self.start
    }

    pub fn is_held(&self) -> bool {
        self.held
    }

    /// Frames made and not heard yet.
    pub fn queued(&self) -> usize {
        self.ring.queued()
    }

    /// How often the queue ran dry while the song played.
    pub fn misses(&self) -> u32 {
        self.misses
    }

    /// The least frames there were when a block was taken since the last call; if none was, how many
    /// there are.
    pub fn take_least(&mut self) -> usize {
        match std::mem::replace(&mut self.least, usize::MAX) {
            usize::MAX => self.queued(),
            least => least,
        }
    }

    // ---- the sound ----

    /// Fades out over the next `frames` of the queue, without taking them.
    fn leave(&mut self, frames: usize) {
        if self.held || self.waiting {
            return;
        }
        let ring = &self.ring;
        if ring.queued() < self.fades.dry {
            self.echo();
            return;
        }
        // (It may be coming back from another stop.)
        let gain = self.fade_gain();
        self.tail.add(frames.min(ring.queued()), |i| {
            let (l, r) = ring.frame(ring.read + i as u64);
            (l * gain, r * gain)
        });
    }

    /// Nothing follows what was just heard: its last [`DRY_FADE`] goes on, backwards and fading.
    fn echo(&mut self) {
        let ring = &self.ring;
        let n = (self.fades.dry as u64).min(ring.read - self.start);
        // (The slot just played holds its frames until another chunk comes.)
        let n = (n as usize).min(ring.chunk);
        let gain = self.fade_gain();
        self.tail.add(n, |i| {
            let (l, r) = ring.frame(ring.read - 1 - i as u64);
            (l * gain, r * gain)
        });
    }

    /// How far the song has come back.
    fn fade_gain(&self) -> f32 {
        1.0 - self.fade_in as f32 / self.fades.into as f32
    }

    /// The song goes on from another place: what is in the queue is not heard.
    fn empty(&mut self) {
        self.leave(self.fades.seek);
        self.epoch = self.epoch.wrapping_add(1);
        self.ring.read = self.ring.write;
        self.start = self.ring.write;
        self.played = 0;
        self.waiting = true;
        self.fade_in = 0;
        self.ended = false;
        self.idle = false;
        self.least = usize::MAX;
    }

    fn hold(&mut self) {
        self.leave(self.fades.stop);
        self.held = true;
    }

    fn resume(&mut self) {
        self.held = false;
        // (A song that had not begun begins as it is.)
        if !self.waiting {
            self.fade_in = self.fades.into;
        }
    }

    /// The queue ran dry in the middle of the song.
    fn miss(&mut self) {
        self.misses = self.misses.saturating_add(1);
        self.least = 0;
        self.waiting = true;
        self.echo();
        self.fade_in = self.fades.into;
    }

    /// The frames that start the song.
    fn wanted(&self) -> usize {
        if self.slow {
            self.slow_prime
        } else {
            self.prime
        }
    }

    /// Whether what the queue lacks will come.
    fn is_running(&self) -> bool {
        !self.ended && !self.idle
    }

    /// The next frames of the queue; returns how many there were.
    fn take(&mut self, left: &mut [f32], right: &mut [f32]) -> usize {
        if self.waiting {
            if self.is_running() && self.queued() < self.wanted() || self.queued() == 0 {
                return left.len();
            }
            self.waiting = false;
        }
        self.least = self.least.min(self.queued());
        let mut at = 0;
        while at < left.len() && self.queued() > 0 {
            if let Some(beat) = self.ring.beat() {
                self.beat = match self.beat.filter(|_| at > 0) {
                    Some(before) => Some(before.and_then(at, beat)),
                    None => Some(beat),
                };
            }
            let (n, end) = self.ring.take(&mut left[at..], &mut right[at..]);
            at += n;
            if let Some(flags) = end {
                self.played += 1;
                self.playing = flags & PLAYING != 0;
            }
        }
        for (l, r) in left[..at].iter_mut().zip(&mut right[..at]) {
            if self.fade_in == 0 {
                break;
            }
            let gain = self.fade_gain();
            *l *= gain;
            *r *= gain;
            self.fade_in -= 1;
        }
        if self.queued() == 0 && !self.is_running() {
            self.waiting = true;
            return left.len();
        }
        at
    }

    fn render(&mut self, left: &mut [f32], right: &mut [f32]) -> bool {
        // (Unless there are frames of the song in it.)
        let bpm = self.beat.map(|beat| beat.bpm(usize::MAX));
        self.beat = bpm.map(|bpm| Beat::standing(bpm, self.rate));
        self.started = true;
        self.touched = true;
        left.fill(0.0);
        right.fill(0.0);
        let n = left.len();
        let got = if self.held { n } else { self.take(left, right) };
        self.tail.mix(&mut left[..got], &mut right[..got]);
        if got < n {
            self.miss();
            self.tail.mix(&mut left[got..], &mut right[got..]);
        }
        !(self.ended && self.queued() == 0 && self.tail.is_over())
    }

    // ---- what the host tells the song ----

    fn tell(&mut self, event: SourceEvent) {
        wire::encode(
            &Command::SourceEvent {
                voice: WORKER_VOICE,
                event,
            },
            &mut self.out,
        );
    }

    fn event(&mut self, event: SourceEvent) {
        match event {
            SourceEvent::Song(SongControl::Stop) => {
                if !self.held {
                    self.hold();
                }
            }
            SourceEvent::Song(SongControl::Play) => {
                let held = self.held;
                if held {
                    self.resume();
                }
                // Behind a stop the song plays on in the worker, if it did when it was heard.
                if !held || !self.playing {
                    self.tell(event);
                    self.drain = false;
                }
            }
            SourceEvent::Song(SongControl::Seek { .. } | SongControl::SeekVoice { .. })
                if self.closed =>
            {
                self.cut();
            }
            SourceEvent::Song(SongControl::Seek { .. } | SongControl::SeekVoice { .. }) => {
                self.empty();
                if std::mem::take(&mut self.held) {
                    // What the worker was not told: the song stays stopped where it is moved to.
                    self.tell(SourceEvent::Song(SongControl::Stop));
                    self.playing = false;
                    self.drain = true;
                }
                self.tell(event);
                if self.playing {
                    // In the worker it may have come to its end, and stopped, already.
                    self.tell(SourceEvent::Song(SongControl::Play));
                }
            }
            // A note struck while nothing moves would be heard when the song goes on.
            SourceEvent::NoteOn { .. } | SourceEvent::Song(SongControl::PreviewOn { .. })
                if self.held => {}
            _ => self.tell(event),
        }
    }
}

/// A [`Queue`] as the mixer plays it. The queue is shared with the module's exports, which run on the
/// same thread between the blocks: nobody ever waits for the lock.
pub struct AheadSource(pub Arc<Mutex<Queue>>);

impl Source for AheadSource {
    fn render(&mut self, left: &mut [f32], right: &mut [f32]) -> bool {
        match self.0.try_lock() {
            Ok(mut queue) => queue.render(left, right),
            Err(_) => {
                left.fill(0.0);
                right.fill(0.0);
                true
            }
        }
    }

    fn event(&mut self, event: SourceEvent) {
        if let Ok(mut queue) = self.0.try_lock() {
            queue.event(event);
        }
    }

    fn beat(&self) -> Option<Beat> {
        self.0.try_lock().ok()?.beat
    }
}
