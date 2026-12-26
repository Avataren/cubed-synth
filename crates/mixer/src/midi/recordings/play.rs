//! A voice that plays a take.

use super::plan::{is_near, FOREVER};
use super::store::{Store, NONE};
use super::{Library, Strike, Take, BLOCK};

/// How long a note takes to go over from where its key came up to the release of its take.
const OVER_SECONDS: f32 = 0.008;
/// How long the end of a take takes whose voice was cut short.
const END_FRAMES: u32 = 288;
/// Blocks before a place whose peak says how loud it is there: 21 ms, more than a turn of the
/// lowest note.
const LEVEL_BLOCKS: usize = 8;
/// A release is made at most so much louder or quieter to meet the note it ends.
const FIT: (f32, f32) = (0.125, 4.0);
/// How fast a take is played at most, when the pitch is moved by hand.
const FASTEST: usize = 4;

/// A place in a take.
#[derive(Clone, Copy, Debug)]
struct Place {
    slot: u32,
    /// Of the block in the slot.
    frame: u32,
    /// Part of a frame, once the pitch was moved.
    part: f32,
    /// Frames to the end.
    left: u32,
}

impl Place {
    /// Goes on by whole frames, all of them inside the take or to its end.
    fn step(&mut self, store: &Store, frames: u32) {
        let frames = frames.min(self.left);
        self.left -= frames;
        self.frame += frames;
        while self.frame >= BLOCK as u32 && self.left > 0 {
            self.frame -= BLOCK as u32;
            self.slot = store.next_block(self.slot);
        }
    }

    /// Goes back, to the start at most; returns by how much.
    fn back(&mut self, store: &Store, frames: u32) -> u32 {
        let mut frame = self.frame as i64 - frames as i64;
        let mut gone = frames;
        while frame < 0 {
            let before = store.block_before(self.slot);
            if before == NONE {
                gone -= frame.unsigned_abs() as u32;
                frame = 0;
                break;
            }
            self.slot = before;
            frame += BLOCK as i64;
        }
        self.frame = frame as u32;
        self.left += gone;
        gone
    }

    /// The loudest it was just before.
    fn level(&self, store: &Store) -> f32 {
        let (mut slot, mut top) = (self.slot, 0.0f32);
        for _ in 0..LEVEL_BLOCKS {
            top = top.max(store.peak(slot));
            slot = store.block_before(slot);
            if slot == NONE {
                break;
            }
        }
        top
    }

    /// Adds the next frames, as many as there are gains, each times its gain and all times `by`;
    /// returns their peak.
    fn add(
        &mut self,
        store: &Store,
        (gain, by): (&[f32], f32),
        ratio: Option<&[f32]>,
        left: &mut [f32],
        right: &mut [f32],
    ) -> f32 {
        if ratio.is_some() || self.part != 0.0 {
            return self.add_bent(store, (gain, by), ratio, left, right);
        }
        let (mut at, mut top) = (0, 0.0f32);
        while at < gain.len() && self.left > 0 {
            let n = (gain.len() - at)
                .min(BLOCK - self.frame as usize)
                .min(self.left as usize);
            let to = at..at + n;
            let peak = store.add(
                self.slot,
                self.frame as usize,
                (&gain[to.clone()], by),
                &mut left[to.clone()],
                &mut right[to],
            );
            top = if peak > top { peak } else { top };
            self.step(store, n as u32);
            at += n;
        }
        top
    }

    /// The same at another speed, through four points around each place (Catmull and Rom).
    fn add_bent(
        &mut self,
        store: &Store,
        (gain, by): (&[f32], f32),
        ratio: Option<&[f32]>,
        left: &mut [f32],
        right: &mut [f32],
    ) -> f32 {
        const ROOM: usize = FASTEST * BLOCK + 4;
        if self.left == 0 {
            return 0.0;
        }
        let (mut l, mut r) = ([0.0f32; ROOM], [0.0f32; ROOM]);
        let speed = |i: usize| ratio.map_or(1.0, |r| r[i].clamp(0.0, FASTEST as f32));
        let far = (0..gain.len()).fold(self.part, |at, i| at + speed(i));
        // One frame before the place and two after the last.
        let mut from = *self;
        let before = from.back(store, 1) as usize;
        let wanted = (far as usize + 4).min(ROOM);
        let mut got = 1 - before;
        while got < wanted && from.left > 0 {
            let n = (wanted - got)
                .min(BLOCK - from.frame as usize)
                .min(from.left as usize);
            let to = got..got + n;
            store.read(
                from.slot,
                from.frame as usize,
                &mut l[to.clone()],
                &mut r[to],
            );
            from.step(store, n as u32);
            got += n;
        }
        let point = |x: &[f32; ROOM], i: usize, f: f32| {
            let (a, b, c, d) = (x[i], x[i + 1], x[i + 2], x[i + 3]);
            let (m, n) = (0.5 * (c - a), 0.5 * (d - b));
            b + f * (m + f * (3.0 * (c - b) - 2.0 * m - n + f * (2.0 * (b - c) + m + n)))
        };
        let (mut at, mut top) = (self.part, 0.0f32);
        for (i, gain) in gain.iter().enumerate() {
            let whole = (at as usize).min(ROOM - 4);
            let part = at - whole as f32;
            let gain = gain * by;
            let (x, y) = (point(&l, whole, part) * gain, point(&r, whole, part) * gain);
            left[i] += x;
            right[i] += y;
            top = top.max(x.abs()).max(y.abs());
            at += speed(i);
        }
        self.part = at.fract();
        self.step(store, at as u32);
        top
    }
}

/// Where a voice is in the take it plays.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Head {
    pub take: u32,
    at: Place,
    /// What it is played louder than it was recorded.
    by: f32,
    /// The place it comes from while it goes over to the release, how loud that is played, and the
    /// frames this took.
    from: Option<(Place, f32, u32)>,
    /// Its key has come up.
    closed: bool,
    /// The peak of the last block.
    pub peak: f32,
}

impl Head {
    /// For a note that is struck a little otherwise than the take's was.
    pub(super) fn new(number: u32, take: &Take, strike: &Strike) -> Head {
        Head {
            take: number,
            at: Place {
                slot: take.reel.start(),
                frame: take.skip,
                part: 0.0,
                left: take.frames - take.skip,
            },
            by: strike.level / take.strike.level,
            from: None,
            closed: false,
            peak: 0.0,
        }
    }

    /// The take has been played to its end.
    pub(crate) fn is_over(&self) -> bool {
        self.at.left == 0
    }
}

/// What a voice has for its take in a block.
pub(crate) struct Lanes<'a> {
    /// The frame its note begins at.
    pub from: usize,
    /// The frame its gate closes at.
    pub closed: Option<usize>,
    pub gain: &'a [f32],
    /// How many times as high it is, if that is not once.
    pub ratio: Option<&'a [f32]>,
}

impl Library {
    /// Adds a voice's block. False if the take ends otherwise than its note does, so that the
    /// voice has to be faded out.
    pub(crate) fn play(
        &mut self,
        head: &mut Head,
        lanes: &Lanes,
        left: &mut [f32; BLOCK],
        right: &mut [f32; BLOCK],
    ) -> bool {
        let take = &mut self.takes[head.take as usize];
        take.used = self.clock;
        let take = *take;
        let store = &self.store;
        head.peak = 0.0;
        let mut fits = true;
        let mut at = lanes.from;
        if let (Some(closed), false) = (lanes.closed, head.closed) {
            let closed = closed.clamp(at, BLOCK);
            self.play_to(head, &take, lanes, at..closed, left, right);
            at = closed;
            head.closed = true;
            fits = head.let_go(&take, store, self.rate);
        }
        self.play_to(head, &take, lanes, at..BLOCK, left, right);
        fits
    }

    fn play_to(
        &self,
        head: &mut Head,
        take: &Take,
        lanes: &Lanes,
        span: std::ops::Range<usize>,
        left: &mut [f32; BLOCK],
        right: &mut [f32; BLOCK],
    ) {
        let n = span.len();
        if n == 0 {
            return;
        }
        let gain = &lanes.gain[span.clone()];
        let ratio = lanes.ratio.map(|ratio| &ratio[span.clone()]);
        let (left, right) = (&mut left[span.clone()], &mut right[span]);
        let ends = !take.whole && head.at.left < END_FRAMES + n as u32;
        if head.from.is_none() && !ends {
            let top = (head.at).add(&self.store, (gain, head.by), ratio, left, right);
            head.peak = head.peak.max(top);
            return;
        }
        let mut own = [0.0f32; BLOCK];
        let own = &mut own[..n];
        own.copy_from_slice(gain);
        if ends {
            for (i, own) in own.iter_mut().enumerate() {
                let left = head.at.left.saturating_sub(i as u32);
                *own *= left.min(END_FRAMES) as f32 / END_FRAMES as f32;
            }
        }
        if let Some((from, by, since)) = &mut head.from {
            let over = (OVER_SECONDS * self.rate).max(1.0);
            let mut old = [0.0f32; BLOCK];
            for (i, (old, gain)) in old.iter_mut().zip(gain).enumerate() {
                let share = ((*since + i as u32) as f32 / over).min(1.0);
                *old = gain * (1.0 - share);
                own[i] *= share;
            }
            from.add(&self.store, (&old[..n], *by), ratio, left, right);
            *since += n as u32;
            if *since as f32 >= over {
                head.from = None;
            }
        }
        let top = (head.at).add(&self.store, (own, head.by), ratio, left, right);
        head.peak = head.peak.max(top);
    }
}

impl Head {
    /// The key comes up: goes over to where the take's did. False if it never did, though the
    /// take goes on.
    fn let_go(&mut self, take: &Take, store: &Store, rate: f32) -> bool {
        let here = take.frames - self.at.left;
        if take.gate == FOREVER {
            return self.at.left == 0;
        }
        if here >= take.gate || is_near(take.gate - take.skip, here - take.skip) {
            return true;
        }
        let (start, slot) = take.gate_block;
        let mut to = Place {
            slot,
            frame: 0,
            part: 0.0,
            left: take.frames - start,
        };
        to.step(store, take.gate - start);
        let fit = self.at.level(store) / to.level(store).max(1e-9);
        // As far from there as brings the turns of the two in step.
        let turn = rate / take.strike.frequency.max(10.0);
        let off = (take.gate - here) as f32 % turn;
        if off > turn * 0.5 {
            to.step(store, (turn - off).round() as u32);
        } else {
            to.back(store, off.round() as u32);
        }
        if to.left == 0 {
            return false;
        }
        self.from = Some((self.at, self.by, 0));
        self.at = to;
        self.by *= fit.clamp(FIT.0, FIT.1);
        true
    }
}
