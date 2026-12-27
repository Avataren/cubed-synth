//! Live sound from one sound card on its way to another: what a microphone or a guitar gives,
//! for the callback that plays the mix.
//!
//! [`input_line`] makes the two ends. The thread that gets the input pushes frames into the
//! [`InputWriter`] as they come; the callback that plays takes what it needs from the
//! [`InputReader`] (`NativeHost::connect_input` puts it there). Neither end waits, locks or
//! allocates.
//!
//! # Two clocks
//!
//! No two sound cards agree on what a second is, and both work in lumps, by threads that are
//! woken a little late. Read as they come, the frames would pile up or run out. So the reader
//! draws a straight line through what it sees of each clock (when a lump came, when a block was
//! asked for), which says how fast each really runs and how far apart the two are, and reads a
//! tiny bit faster or slower to keep that distance: the way from in to out, the **delay**. The
//! speed is off by a thousandth at most (less than 2 cents) and only while the delay changes.
//!
//! # As little delay as is safe
//!
//! What the delay has to be follows from the sizes of the lumps and of the blocks and from how
//! they lie to each other. A block can only be made of what has come before it: the reader notes
//! for each what delay it would have needed had every lump come a millisecond later
//! ([`EARLY`]), and keeps the largest of the last half minute. With one clock for both (a sound
//! card with an input and an output) that is a block, and the time from a lump to the block after
//! it. With two clocks the lumps wander past the blocks, and every order comes up some day: then
//! it is a block and a lump. It takes the second once it has seen that the clocks differ or once
//! it ran dry. A thread that comes later than ever before is a gap once, and the delay is longer
//! from then on.
//!
//! # No clicks
//!
//! It begins with a fade. When it runs dry it plays what it played last backwards while it fades
//! (no step, and no need for frames kept back for that), and begins again when there is
//! enough. When far too much has come (the output stood still) it goes over to the newest with a
//! crossfade.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;
use std::time::Instant;

mod clock;
mod kernel;

use clock::{Line, Most};
use kernel::Kernel;

/// How much later than it did every lump may come without a gap, seconds.
pub const EARLY: f64 = 0.001;
/// What the delay is longer than what was needed, seconds: it is steered, and a few frames off.
const SPARE: f64 = 0.0003;
/// What waits between the two ends at most, seconds; what comes on top of it is lost.
const ROOM: f64 = 0.5;
/// Lumps that can wait to be looked at.
const LUMPS: usize = 1024;
/// It listens to both clocks for so long before it plays, seconds.
const LISTEN: f64 = 0.2;
/// How long the longest delay that was needed counts, seconds; twice as long after every gap.
const REMEMBER: f64 = 30.0;
const REMEMBER_MOST: f64 = 960.0;
/// A difference in speed that is no mistake of the measurement, and how long it is measured.
const APART: f64 = 25e-6;
const MEASURE: f64 = 15.0;
/// The most the speed is off while the delay changes, and over how many seconds it does.
const BEND: f64 = 0.001;
const SETTLE: f64 = 2.0;
/// More than this over the delay that is wanted (seconds) is jumped over.
const FAR: f64 = 0.02;
/// A thread that is later than a lump and this (seconds) stood still: that is a gap, and nothing
/// to be ready for the next time.
const STOOD: f64 = 0.01;
/// For so long after the output stood still it may ask for all that it missed at once, seconds:
/// what waited is there for that, and nothing is learned from it.
const CALM: f64 = 0.05;
/// The fades, seconds.
const RISE: f64 = 0.01;
const FALL: f64 = 0.004;

/// So many frames had come at a time.
#[derive(Clone, Copy, Debug)]
struct Lump {
    at: f64,
    /// All of the frames so far, those of this lump included.
    frames: u64,
    /// Frames were lost before it.
    broken: bool,
}

/// What both ends and the host see.
#[derive(Debug, Default)]
pub(crate) struct Shared {
    /// Seconds (f32 bits); 0 while nothing is played.
    delay: AtomicU32,
    gaps: AtomicU32,
}

impl Shared {
    pub fn delay(&self) -> Option<f64> {
        let delay = f32::from_bits(self.delay.load(Ordering::Relaxed));
        (delay > 0.0).then_some(f64::from(delay))
    }

    pub fn gaps(&self) -> u32 {
        self.gaps.load(Ordering::Relaxed)
    }
}

/// The end of the thread that gets the input.
pub struct InputWriter {
    samples: rtrb::Producer<f32>,
    lumps: rtrb::Producer<Lump>,
    since: Instant,
    channels: usize,
    frames: u64,
    lost: u64,
    broken: bool,
}

/// The end of the callback that plays.
pub struct InputReader {
    samples: rtrb::Consumer<f32>,
    lumps: rtrb::Consumer<Lump>,
    shared: Arc<Shared>,
    since: Instant,
    channels: usize,
    rate_in: f64,
    rate_out: f64,
    kernel: Kernel,
    /// What came and may still be read, by channel; its first frame is number `first`.
    held: [Vec<f32>; 2],
    first: u64,
    /// What came in and what was played, over time.
    came: Line,
    went: Line,
    /// Frames played so far, and when the last callback began.
    played: u64,
    now: f64,
    begun: Option<f64>,
    /// The lumps of the last moment, and what had come before them.
    recent: VecDeque<Lump>,
    settled: u64,
    last: Lump,
    /// From this frame on nothing is missing between two of them.
    whole: u64,
    /// The largest lump, how far the frames were behind their line just before a lump, what the
    /// blocks took, and the delay every block needed; all in frames of the input.
    lump: Most,
    behind: Most,
    taken: Most,
    needed: Most,
    /// What the blocks since the last lump needed. It counts when the next one comes: if the input
    /// stands still, no delay would have been enough.
    asked: f64,
    /// How far the two speeds are from what was said, in the middle; whether any order of lumps
    /// and blocks can come up.
    apart: f64,
    any_order: bool,
    /// When the output is steady again after it stood still.
    calm: f64,
    /// It ran dry at this time, and it is not known yet for how long.
    dry: Option<f64>,
    /// It played before.
    known: bool,
    /// Frames of the input to a frame of the output.
    step: f64,
    playing: Option<Head>,
    leaving: Option<Head>,
    closed: bool,
}

/// A place where the input is read.
#[derive(Clone, Copy, Debug)]
struct Head {
    at: f64,
    gain: f32,
    /// What the gain changes by in a frame.
    turn: f32,
    back: bool,
}

/// Both ends of a line from an input of `rate` frames a second and 1 or 2 channels to an output
/// of `rate_out`. Allocates all it will ever need.
pub fn input_line(rate: f64, channels: usize, rate_out: f64) -> (InputWriter, InputReader) {
    let rate = rate.clamp(1_000.0, 768_000.0);
    let rate_out = rate_out.clamp(1_000.0, 768_000.0);
    let channels = channels.clamp(1, 2);
    let room = (rate * ROOM) as usize;
    let (samples_in, samples) = rtrb::RingBuffer::new(room * channels);
    let (lumps_in, lumps) = rtrb::RingBuffer::new(LUMPS);
    let since = Instant::now();
    let writer = InputWriter {
        samples: samples_in,
        lumps: lumps_in,
        since,
        channels,
        frames: 0,
        lost: 0,
        broken: false,
    };
    let held = |channel: usize| Vec::with_capacity(if channel < channels { room * 2 } else { 0 });
    let reader = InputReader {
        samples,
        lumps,
        shared: Arc::default(),
        since,
        channels,
        rate_in: rate,
        rate_out,
        kernel: Kernel::new(rate, rate_out),
        held: std::array::from_fn(held),
        first: 0,
        came: Line::new(rate),
        went: Line::new(rate_out),
        played: 0,
        now: 0.0,
        begun: None,
        recent: VecDeque::with_capacity(LUMPS),
        settled: 0,
        last: Lump {
            at: 0.0,
            frames: 0,
            broken: false,
        },
        whole: 0,
        lump: Most::new(REMEMBER),
        behind: Most::new(REMEMBER),
        taken: Most::new(REMEMBER),
        needed: Most::new(REMEMBER),
        asked: 0.0,
        apart: 0.0,
        any_order: false,
        calm: 0.0,
        dry: None,
        known: false,
        step: rate / rate_out,
        playing: None,
        leaving: None,
        closed: false,
    };
    (writer, reader)
}

impl InputWriter {
    pub fn channels(&self) -> usize {
        self.channels
    }

    /// Frames that found no room, as nobody read.
    pub fn lost(&self) -> u64 {
        self.lost
    }

    /// The other end is gone: another input was connected, or the output was closed.
    pub fn is_abandoned(&self) -> bool {
        self.samples.is_abandoned()
    }

    /// Hands over frames that just came (interleaved if there are two channels). Call it as soon
    /// as they are there: the time of the call counts. Returns how many had room.
    pub fn push(&mut self, interleaved: &[f32]) -> usize {
        let frames = interleaved.len() / self.channels;
        self.push_iter(frames, interleaved.iter().copied())
    }

    /// The same for samples that are made on the way (converted, or picked out of more channels):
    /// `frames` times the channels of them.
    pub fn push_iter(&mut self, frames: usize, samples: impl Iterator<Item = f32>) -> usize {
        self.push_at(frames, samples, self.since.elapsed().as_secs_f64())
    }

    /// The same at a time of a clock the caller has; the reader is told the time by the same one
    /// ([`InputReader::begin_at`]). Seconds.
    pub fn push_at(&mut self, frames: usize, samples: impl Iterator<Item = f32>, at: f64) -> usize {
        let room = (self.samples.slots() / self.channels).min(frames);
        self.lost += (frames - room) as u64;
        let Ok(chunk) = self.samples.write_chunk_uninit(room * self.channels) else {
            return 0;
        };
        let written = chunk.fill_from_iter(samples) / self.channels;
        self.frames += written as u64;
        if written > 0 {
            let broken = std::mem::take(&mut self.broken);
            let told = self.lumps.push(Lump {
                at,
                frames: self.frames,
                broken,
            });
            // (Without room for it the next one tells of both.)
            self.broken = broken && told.is_err();
        }
        self.broken |= written < frames;
        written
    }
}

impl InputReader {
    pub(crate) fn shared(&self) -> Arc<Shared> {
        self.shared.clone()
    }

    /// Seconds from the moment a frame is at the input until the callback begins that plays it,
    /// while it plays: the time a frame waits in its lump for the frames after it is in it. What
    /// the two devices need on top of that they say themselves (`NativeHost::output_latency` goes
    /// on where this ends).
    pub fn delay(&self) -> Option<f64> {
        self.shared.delay()
    }

    /// How often it ran dry while the input went on.
    pub fn gaps(&self) -> u32 {
        self.shared.gaps()
    }

    /// Fades out and plays no more.
    pub fn close(&mut self) {
        self.closed = true;
        self.stop();
    }

    /// Closed, and nothing of it sounds.
    pub fn is_over(&self) -> bool {
        self.closed && self.playing.is_none() && self.leaving.is_none()
    }

    /// Once for every callback, before it reads its frames, all of `frames` of them.
    pub fn begin(&mut self, frames: usize) {
        self.begin_at(frames, self.since.elapsed().as_secs_f64());
    }

    /// The same at a time that is told ([`InputWriter::push_at`]).
    pub fn begin_at(&mut self, frames: usize, now: f64) {
        self.fetch();
        self.now = now;
        let begun = *self.begun.get_or_insert(now);
        let slack = self.rate_out * (FAR + STOOD) + 2.0 * frames as f64;
        if !self.went.see(now, self.played as f64, slack) {
            self.calm = now + CALM;
        }
        let calm = now >= self.calm;
        while let Some(lump) = self.recent.front().filter(|lump| lump.at <= now - EARLY) {
            self.settled = lump.frames;
            self.recent.pop_front();
        }

        // What this block takes, how far behind what came is, and the delay that asks for.
        let ahead = self.played as f64 - self.went.frames(now);
        let speed = self.came.rate() / self.went.rate();
        let taken = (frames as f64 + ahead) * speed + self.kernel.side() as f64 + 1.0;
        let behind = self.came.frames(now) - self.settled as f64;
        if calm {
            self.taken.see(now, taken);
            self.asked = self.asked.max(behind + taken);
        }
        self.compare(now, begun, frames);
        let Some(wanted) = self.wanted() else { return };

        let here = self.came.frames(now) + ahead * speed;
        if let Some(head) = self.playing {
            let over = here - head.at - wanted;
            if !calm {
                self.step = speed;
            } else if over > self.rate_in * FAR && self.leaving.is_none() {
                // Too much to be caught up with in secret.
                self.leaving = Some(Head {
                    turn: -self.turn(FALL),
                    ..head
                });
                let at = head.at + over;
                self.playing = Some(self.head(at));
                self.step = speed;
            } else {
                let bend = (over / (self.rate_in * SETTLE)).clamp(-BEND, BEND);
                self.step = speed * (1.0 + bend);
            }
        } else if calm && !self.closed && self.is_ready(now, begun) {
            let at = here - wanted;
            let end = at + frames as f64 * speed + (self.kernel.side() + 1) as f64;
            // (So much before it is there as a fade that goes back would take.)
            let first = self.first.max(self.whole) as f64;
            let starts = at - first >= self.back() as f64;
            if starts && end <= self.end() as f64 {
                self.playing = Some(self.head(at));
                self.known = true;
                self.step = speed;
            }
        }
        let delay = self
            .playing
            .map_or(0.0, |head| ((here - head.at) / self.came.rate()).max(1e-6));
        let bits = (delay as f32).to_bits();
        self.shared.delay.store(bits, Ordering::Relaxed);
    }

    /// The next frames of what [`begin`](InputReader::begin) announced. False, and silence, if
    /// there is nothing to be heard.
    pub fn read(&mut self, left: &mut [f32], right: &mut [f32]) -> bool {
        let n = left.len().min(right.len());
        let calm = self.now >= self.calm;
        self.played += n as u64;
        if self.playing.is_none() && self.leaving.is_none() {
            left[..n].fill(0.0);
            right[..n].fill(0.0);
            return false;
        }
        for i in 0..n {
            let mut sum = [0.0; 2];
            if let Some(mut head) = self.playing {
                if head.at + (self.kernel.side() + 1) as f64 > self.end() as f64 {
                    self.dry = calm.then_some(self.last.at);
                    self.stop();
                } else {
                    head.gain = (head.gain + head.turn).min(1.0);
                    sum = self.sound(&head);
                    head.at += self.step;
                    self.playing = Some(head);
                }
            }
            if let Some(mut head) = self.leaving {
                head.gain += head.turn;
                let step = if head.back { -self.step } else { self.step };
                let side = self.kernel.side() as f64;
                let there = head.at - side >= self.first as f64
                    && head.at + side + 1.0 <= self.end() as f64;
                if head.gain <= 0.0 || !there {
                    self.leaving = None;
                } else {
                    let more = self.sound(&head);
                    sum = [sum[0] + more[0], sum[1] + more[1]];
                    head.at += step;
                    self.leaving = Some(head);
                }
            }
            (left[i], right[i]) = (sum[0], sum[1]);
        }
        true
    }

    /// The frame behind the last one that came.
    fn end(&self) -> u64 {
        self.first + self.held[0].len() as u64
    }

    /// A gain that goes all the way in so many seconds.
    fn turn(&self, seconds: f64) -> f32 {
        (1.0 / (seconds * self.rate_out)) as f32
    }

    fn head(&self, at: f64) -> Head {
        Head {
            at,
            gain: 0.0,
            turn: self.turn(RISE),
            back: false,
        }
    }

    /// What plays goes back the way it came, and fades.
    fn stop(&mut self) {
        if let Some(head) = self.playing.take() {
            self.leaving = Some(Head {
                at: head.at - self.step,
                gain: head.gain,
                turn: -self.turn(FALL),
                back: true,
            });
        }
    }

    fn sound(&self, head: &Head) -> [f32; 2] {
        let at = head.at - self.first as f64;
        let [left, right] = &self.held;
        let sound = if self.channels == 2 {
            self.kernel.read([left, right], at)
        } else {
            let [one] = self.kernel.read([left], at);
            [one, one]
        };
        sound.map(|x| x * head.gain)
    }

    /// Whether both clocks were looked at long enough to play.
    fn is_ready(&self, now: f64, begun: f64) -> bool {
        // (Where it goes on after a pause it knows most of what it has to.)
        let (lumps, seconds) = if self.known { (4, 0.0) } else { (8, LISTEN) };
        self.came.seen() >= lumps && self.went.seen() >= 4 && now - begun >= seconds
    }

    /// Takes what came since the last time.
    fn fetch(&mut self) {
        self.make_room();
        while let Ok(lump) = self.lumps.pop() {
            let size = (lump.frames - self.last.frames) as f64;
            let slack = self.rate_in * STOOD + 2.0 * size.max(self.lump.get().unwrap_or(0.0));
            let before = self.last.frames as f64;
            if lump.broken {
                // What plays ends here, and it begins again behind the hole.
                self.stop();
                self.whole = self.last.frames;
                self.came.begin_again();
            }
            let same = self.came.see(lump.at, lump.frames as f64, slack);
            self.lump.see(lump.at, size);
            if same {
                let behind = self.came.frames(lump.at) - before;
                if behind <= self.usual() {
                    self.behind.see(lump.at, behind);
                    if self.asked > 0.0 {
                        self.needed.see(lump.at, self.asked);
                    }
                }
            }
            self.asked = 0.0;
            if let Some(last) = self.dry.take() {
                // A gap in what was heard; if the input itself paused, there was nothing to do.
                let late = (lump.at - last) * self.rate_in;
                if late <= self.usual() + size {
                    self.shared.gaps.fetch_add(1, Ordering::Relaxed);
                    self.any_order = true;
                    for most in [&mut self.behind, &mut self.taken, &mut self.needed] {
                        most.hold = (most.hold * 2.0).min(REMEMBER_MOST);
                    }
                }
            }
            self.last = lump;
            if self.recent.len() == self.recent.capacity() {
                self.recent.pop_front();
            }
            self.recent.push_back(lump);
        }
        let room = self.held[0].capacity() - self.held[0].len();
        let frames = (self.samples.slots() / self.channels).min(room);
        let Ok(chunk) = self.samples.read_chunk(frames * self.channels) else {
            return;
        };
        let (a, b) = chunk.as_slices();
        for samples in [a, b] {
            for (channel, held) in self.held[..self.channels].iter_mut().enumerate() {
                held.extend(samples.iter().skip(channel).step_by(self.channels));
            }
        }
        chunk.commit_all();
    }

    /// How many frames before a place are kept.
    fn back(&self) -> u64 {
        (FALL * self.rate_out * self.step) as u64 + 2 * self.kernel.side() as u64 + 4
    }

    /// Lets go of the frames nobody will read any more.
    fn make_room(&mut self) {
        let back = self.back();
        let heads = [self.playing, self.leaving];
        let least = heads.iter().flatten().map(|head| head.at.max(0.0) as u64);
        let from = match least.min() {
            Some(at) => at.saturating_sub(back),
            // Waiting: as much as it could want to begin with.
            None => self
                .end()
                .saturating_sub(self.held[0].capacity() as u64 / 2),
        };
        let done = from.saturating_sub(self.first) as usize;
        if done > self.held[0].capacity() / 8 {
            for held in &mut self.held[..self.channels] {
                held.drain(..done);
            }
            self.first += done as u64;
        }
    }

    /// How far behind its line what came may be before it counts as standing still.
    fn usual(&self) -> f64 {
        let often = f64::from(self.shared.gaps().min(4));
        2.0 * self.lump.get().unwrap_or(0.0) + self.rate_in * STOOD * (1.0 + often)
    }

    /// Whether the two clocks are one.
    fn compare(&mut self, now: f64, begun: f64, frames: usize) {
        let said = self.rate_in / self.rate_out;
        let apart = self.came.rate() / self.went.rate() / said - 1.0;
        let weight = (frames as f64 / self.rate_out / MEASURE).min(1.0);
        self.apart += (apart - self.apart) * weight * 2.0;
        self.any_order |= now - begun > MEASURE && self.apart.abs() > APART;
    }

    /// The delay that is safe, in frames of the input.
    fn wanted(&self) -> Option<f64> {
        let needed = self.needed.get()? + self.rate_in * SPARE;
        if !self.any_order {
            return Some(needed);
        }
        let any = self.behind.get()? + self.taken.get()? + self.rate_in * (EARLY + SPARE);
        Some(any.max(needed))
    }
}
