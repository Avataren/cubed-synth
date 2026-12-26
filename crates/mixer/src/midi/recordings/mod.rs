//! Notes a song plays again and again, kept as it plays them and heard from memory afterwards.
//!
//! ```text
//! at load:   Sequencer -> MidiSynth without a sound -> Rehearsal -> Plan
//! a block:   voices -- live --+-> gain -> sum -> the patch's effects -> strip
//!                 `-> kept as a take            ^
//!            Library: takes that are played ----+ (level, fades and all)
//! ```
//!
//! Only voices that sound anyway are recorded, one take a note, before their level: volume, pan,
//! effects and which voice gives way to which stay live. A note whose voice plays a take leaves
//! its patch at rest.
//!
//! **What a take can play.** The same key under the same settings ([`Key`]), struck about as
//! hard, and held no longer than the take was: a note that is let go earlier goes over to the
//! take's own release in 8 to 48 ms, longer the slower that is ([`After`]: a bar of wood that
//! rings on has none). (Not much earlier, if the sound dies away under its key or the note is
//! over before a held sound has come to its level.) A take whose voice was taken away while it
//! could still be heard plays only notes that are known to end sooner, by the next stroke on
//! their key or by their group. So the length a note *will* have is looked up in the plan; when
//! its key comes up is the live gate's business. If the two disagree (the tempo was changed under
//! a held note, a loop's seam came), the note ends as the take does.
//!
//! **Takes in turn.** A sound that varies from note to note has up to four takes and never plays
//! the last one again. There are two before the first one is played, and another is made each time
//! those there are have all been played once.
//!
//! **Unisons.** Two notes from one take that start together are not two players but one, twice as
//! loud and in the middle. So a take is not started again within 40 ms, another one is played, and
//! a group that has unisons has takes for one player more.
//!
//! **Room.** All memory is taken when the song is loaded. When it is full, what fewer notes ask
//! for makes room for what more ask for, and else a note stays live.

mod laws;
mod plan;
mod play;
mod store;
mod table;
#[cfg(test)]
mod tests;

pub(crate) use plan::{Key, PartSound, Rehearsal};
pub(crate) use play::{Head, Lanes as TakeLanes};
pub(crate) use table::{After, Patch};
#[cfg(test)]
pub(crate) use tests::Laws;

use super::BLOCK;
use plan::{is_near, Need, Plan, FOREVER};
use store::{Reel, Refused, Store, NONE, PAGE, PAGE_BYTES};

/// Whether a song keeps the notes it plays to play them again from memory.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Recordings {
    /// Every note is made as it is heard.
    #[default]
    Off,
    /// Notes that come again are recorded, in at most this much memory: 64 is good for a program
    /// of its own, 32 for a browser. For a song that goes round; one that is heard once has
    /// less of it. The same song, bank and seed still give the same samples, but not those
    /// they give without.
    On { megabytes: u16 },
}

/// How many takes a sound may have.
const TAKES: usize = 4;
/// How many there are of one that varies before the first is played.
const LEAST: usize = 2;
/// A voice that was taken away this far under its own peak (-60 dB) had rung out.
const RUNG_OUT: f32 = 1e-3;
/// The end of a take that is this quiet (-80 dB) is not kept.
const SILENT: f32 = 1e-4;
/// Notes that start this near to each other are played at once.
const TOGETHER_SECONDS: f32 = 0.04;
/// How long a sound is guessed to ring on after its key, when it is asked whether there is room.
const RING_SECONDS: f32 = 0.5;

/// What a voice does with its note.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Cue {
    Live,
    Keep(u32),
    Play(Head),
}

/// What the notes of a [`Key`] still differ in, and what else a take is told of its own.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Strike {
    /// In Hz.
    pub frequency: f32,
    /// How loud the patch is for the note's velocity ([`Patch::loudness`]).
    pub level: f32,
    /// What the patch does when its key comes up ([`Patch::after`]).
    pub after: After,
}

/// One note as it was played once.
#[derive(Clone, Copy, Debug)]
struct Take {
    reel: Reel,
    group: u32,
    /// The voice that makes it is under way.
    making: bool,
    /// The frame of the first block it begins at.
    skip: u32,
    /// Frames, from the start of the first block.
    frames: u32,
    /// Where its key came up, counted like `frames`, and a block near there: the frame it starts
    /// at, and its slot.
    gate: u32,
    gate_block: (u32, u32),
    /// It was heard to its end.
    whole: bool,
    top: f32,
    /// What it was after the last block that could be heard.
    heard: Heard,
    strike: Strike,
    /// The block it last sounded in, and the one a note last began in.
    used: u32,
    started: u32,
    /// Takes of the same worth, the oldest first.
    worth: u8,
    before: u32,
    after: u32,
}

/// A take as long as it was after one of its blocks.
#[derive(Clone, Copy, Debug)]
struct Heard {
    reel: Reel,
    frames: u32,
    /// Of the block.
    slot: u32,
}

impl Heard {
    const NOTHING: Heard = Heard {
        reel: Reel::EMPTY,
        frames: 0,
        slot: NONE,
    };
}

impl Take {
    /// Whether it can stand in for a note.
    fn serves(&self, need: &Need) -> bool {
        let length = self.frames - self.skip;
        let ends = |after: u32| self.whole || (need.until != FOREVER && length >= after);
        if need.one_shot {
            return ends(need.until);
        }
        if self.gate == FOREVER {
            // It died away under its key, or was taken away there.
            return if need.until <= need.gate {
                ends(need.until)
            } else {
                self.whole && need.gate >= length
            };
        }
        let gate = self.gate - self.skip;
        if need.until <= need.gate && need.until <= gate {
            true
        } else if is_near(gate, need.gate) {
            ends(need.until)
        } else if need.gate < gate {
            ends((gate - need.gate).saturating_add(need.until))
        } else {
            false
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct Group {
    takes: [u32; TAKES],
    count: u8,
    /// Notes played from takes since the last take was made.
    since: u8,
    last: u32,
}

/// What became of a song's notes so far.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RecordingsStatus {
    /// Bytes taken, and bytes of them that hold recordings.
    pub taken: usize,
    pub used: usize,
    pub takes: usize,
    /// Notes played from takes, made into takes, and neither.
    pub played: u64,
    pub kept: u64,
    pub live: u64,
}

/// The recordings of one song.
pub(crate) struct Library {
    rate: f32,
    plan: Plan,
    groups: Vec<Group>,
    store: Store,
    takes: Vec<Take>,
    /// Takes that are not in use, through `after`.
    free: u32,
    /// The takes of each worth: the first and the last, and how many pages they have.
    shelves: [(u32, u32, u32); 64],
    /// Blocks played.
    clock: u32,
    /// The blocks of [`TOGETHER_SECONDS`].
    together: u32,
    /// The song goes round, so that every note comes again.
    looped: bool,
    /// How much faster than written it plays.
    speed: f32,
    status: RecordingsStatus,
}

impl Library {
    /// Takes the memory. Off the audio thread.
    pub(crate) fn new(rehearsal: Rehearsal, rate: f32, megabytes: u16) -> Library {
        let plan = rehearsal.plan();
        let each = PAGE_BYTES + size_of::<Take>();
        let pages = (megabytes as u64 * 1_000_000 / each as u64) as usize;
        let take = |n: usize| Take {
            reel: Reel::EMPTY,
            group: NONE,
            making: false,
            skip: 0,
            frames: 0,
            gate: FOREVER,
            gate_block: (0, NONE),
            whole: false,
            top: 0.0,
            heard: Heard::NOTHING,
            strike: Strike::default(),
            used: 0,
            started: 0,
            worth: 0,
            before: NONE,
            after: if n + 1 < pages { n as u32 + 1 } else { NONE },
        };
        let group = Group {
            takes: [NONE; TAKES],
            count: 0,
            since: 0,
            last: NONE,
        };
        Library {
            rate,
            groups: vec![group; plan.groups.len()],
            plan,
            store: Store::new(pages),
            takes: (0..pages).map(take).collect(),
            free: if pages > 0 { 0 } else { NONE },
            shelves: [(NONE, NONE, 0); 64],
            // So that nothing counts as used a moment ago.
            clock: 1 << 10,
            together: (TOGETHER_SECONDS * rate) as u32 / BLOCK as u32,
            looped: true,
            speed: 1.0,
            status: RecordingsStatus {
                taken: pages * each,
                ..RecordingsStatus::default()
            },
        }
    }

    pub(crate) fn set_looped(&mut self, on: bool) {
        self.looped = on;
    }

    pub(crate) fn set_speed(&mut self, speed: f32) {
        self.speed = speed;
    }

    pub(crate) fn next_block(&mut self) {
        self.clock = self.clock.wrapping_add(1);
    }

    pub(crate) fn status(&self) -> RecordingsStatus {
        let pages = self.shelves.iter().map(|(_, _, pages)| *pages as usize);
        RecordingsStatus {
            used: pages.sum::<usize>() * PAGE_BYTES,
            ..self.status
        }
    }

    /// Whether a voice plays or makes a take. One whose note was dropped before it was heard
    /// tells nobody, so this goes by the clock.
    fn is_busy(&self, take: u32) -> bool {
        self.clock.wrapping_sub(self.takes[take as usize].used) <= 1
    }

    // ----- a note starts -------------------------------------------------------

    /// What a voice is to do with the note that event `number` strikes under `key`.
    pub(crate) fn cue(&mut self, number: u32, key: Option<Key>, strike: &Strike) -> Cue {
        let cue = self.choose(number, key, strike);
        *(match cue {
            Cue::Live => &mut self.status.live,
            Cue::Keep(_) => &mut self.status.kept,
            Cue::Play(_) => &mut self.status.played,
        }) += 1;
        cue
    }

    fn choose(&mut self, number: u32, key: Option<Key>, strike: &Strike) -> Cue {
        let Some(note) = self.plan.note(number).copied() else {
            return Cue::Live;
        };
        let planned = self.plan.groups[note.group as usize];
        if note.last && !self.looped {
            // Nobody asks for these again: they are the first to make room.
            for take in self.takes_of(note.group) {
                self.shelve(take, 0);
            }
        }
        if key != Some(planned.key) {
            return Cue::Live;
        }
        let scaled = |frames: u32| match frames {
            FOREVER => FOREVER,
            frames => (frames as f32 / self.speed) as u32,
        };
        let need = Need {
            gate: scaled(note.need.gate),
            until: scaled(note.need.until),
            ..note.need
        };
        // One that nobody finished: its note was dropped before it was heard.
        for take in self.takes_of(note.group) {
            if self.takes[take as usize].making && !self.is_busy(take) {
                self.drop(take);
            }
        }
        let group = self.groups[note.group as usize];
        let mut fit = 0;
        let mut best = NONE;
        for take in self.takes_of(note.group) {
            let this = &self.takes[take as usize];
            if this.making || !this.serves(&need) {
                continue;
            }
            fit += 1;
            if self.clock.wrapping_sub(this.started) < self.together {
                continue;
            }
            let rested = |take: u32| {
                let used = self.clock.wrapping_sub(self.takes[take as usize].used);
                (take != group.last, used)
            };
            if best == NONE || rested(take) > rested(best) {
                best = take;
            }
        }
        let wanted = planned.takes.min(TAKES as u8);
        let comes = note.returns || self.looped;
        let enough = fit >= LEAST.min(wanted as usize);
        let more = group.count < wanted && group.since >= group.count && comes;
        let none = !enough || best == NONE;
        if none || more {
            if comes {
                if let Some(take) = self.make(&note, &need, wanted, strike) {
                    return Cue::Keep(take);
                }
            }
            if none {
                return Cue::Live;
            }
        }
        let state = &mut self.groups[note.group as usize];
        state.since = state.since.saturating_add(1);
        state.last = best;
        let take = &mut self.takes[best as usize];
        (take.used, take.started) = (self.clock, self.clock);
        Cue::Play(Head::new(best, take, strike))
    }

    fn takes_of(&self, group: u32) -> impl Iterator<Item = u32> {
        let group = self.groups[group as usize];
        group.takes.into_iter().take(group.count as usize)
    }

    /// Finds room for a take of a note.
    fn make(&mut self, note: &plan::Note, need: &Need, wanted: u8, strike: &Strike) -> Option<u32> {
        if self.groups[note.group as usize].count >= wanted {
            // It takes the place of one that can do less.
            let less = self.takes_of(note.group).filter(|take| {
                let take = &self.takes[*take as usize];
                let gate = take.gate.min(take.frames) - take.skip;
                !take.making && !take.serves(need) && (need.one_shot || gate <= need.gate)
            });
            let shortest = less.min_by_key(|take| self.takes[*take as usize].frames)?;
            if self.is_busy(shortest) {
                return None;
            }
            self.drop(shortest);
        }
        let known = need.gate.min(need.until).min((self.rate * 4.0) as u32);
        let blocks = (known + (self.rate * RING_SECONDS) as u32) as usize / BLOCK;
        let pages = blocks * 2 / PAGE + 1;
        // What is worth more, or as much, stays.
        let below = &self.shelves[..note.worth as usize];
        let room = self.store.free_pages() + below.iter().map(|s| s.2 as usize).sum::<usize>();
        if room < pages {
            return None;
        }
        if self.free == NONE && !self.make_room(note.worth) {
            return None;
        }
        let take = self.free;
        let this = &mut self.takes[take as usize];
        self.free = this.after;
        *this = Take {
            reel: Reel::EMPTY,
            group: note.group,
            making: true,
            skip: NONE,
            frames: 0,
            gate: FOREVER,
            gate_block: (0, NONE),
            whole: false,
            top: 0.0,
            heard: Heard::NOTHING,
            strike: *strike,
            used: self.clock,
            started: self.clock,
            worth: note.worth,
            before: NONE,
            after: NONE,
        };
        self.link(take);
        self.status.takes += 1;
        let group = &mut self.groups[note.group as usize];
        group.takes[group.count as usize] = take;
        group.count += 1;
        group.since = 0;
        group.last = take;
        Some(take)
    }

    /// Drops the oldest take that is worth less than `worth`.
    fn make_room(&mut self, worth: u8) -> bool {
        for shelf in 0..worth as usize {
            let mut take = self.shelves[shelf].0;
            while take != NONE {
                if !self.is_busy(take) {
                    self.drop(take);
                    return true;
                }
                take = self.takes[take as usize].after;
            }
        }
        false
    }

    fn link(&mut self, take: u32) {
        let this = self.takes[take as usize];
        let shelf = &mut self.shelves[this.worth as usize];
        let last = std::mem::replace(&mut shelf.1, take);
        shelf.2 += this.reel.pages;
        if last == NONE {
            shelf.0 = take;
        } else {
            self.takes[last as usize].after = take;
        }
        let this = &mut self.takes[take as usize];
        (this.before, this.after) = (last, NONE);
    }

    fn unlink(&mut self, take: u32) {
        let this = self.takes[take as usize];
        let shelf = &mut self.shelves[this.worth as usize];
        shelf.2 -= this.reel.pages;
        match this.before {
            NONE => shelf.0 = this.after,
            before => self.takes[before as usize].after = this.after,
        }
        match this.after {
            NONE => shelf.1 = this.before,
            after => self.takes[after as usize].before = this.before,
        }
    }

    fn shelve(&mut self, take: u32, worth: u8) {
        self.unlink(take);
        self.takes[take as usize].worth = worth;
        self.link(take);
    }

    /// Forgets a take. A voice that makes or plays it notices by itself.
    fn drop(&mut self, take: u32) {
        self.unlink(take);
        let group = &mut self.groups[self.takes[take as usize].group as usize];
        let count = group.count as usize;
        if let Some(at) = group.takes[..count].iter().position(|t| *t == take) {
            group.takes[at] = group.takes[count - 1];
            group.count -= 1;
        }
        let this = &mut self.takes[take as usize];
        self.store.clear(&mut this.reel);
        this.group = NONE;
        this.making = false;
        this.after = std::mem::replace(&mut self.free, take);
        self.status.takes -= 1;
    }

    // ----- a note is recorded --------------------------------------------------

    /// Adds a voice's block to its take. `skip` is the frame its note began at, if it did in this
    /// block, and `closed` the one its gate closed at. False if the take is given up.
    pub(crate) fn keep(
        &mut self,
        take: u32,
        left: &[f32; BLOCK],
        right: &[f32; BLOCK],
        skip: usize,
        closed: Option<usize>,
    ) -> bool {
        let worth = self.takes[take as usize].worth;
        loop {
            let this = &mut self.takes[take as usize];
            let pages = this.reel.pages;
            let kept = self.store.push(&mut this.reel, left, right);
            this.used = self.clock;
            self.shelves[worth as usize].2 += this.reel.pages - pages;
            match kept {
                Ok((slot, top)) => {
                    if this.skip == NONE {
                        this.skip = skip as u32;
                    }
                    if let (Some(closed), FOREVER) = (closed, this.gate) {
                        this.gate = this.frames + closed as u32;
                        this.gate_block = (this.frames, slot);
                    }
                    this.top = if top > this.top { top } else { this.top };
                    this.frames += BLOCK as u32;
                    if top > this.top * SILENT {
                        this.heard = Heard {
                            reel: this.reel,
                            frames: this.frames,
                            slot,
                        };
                    }
                    return true;
                }
                Err(Refused::Full) if self.make_room(worth) => {}
                Err(_) => {
                    self.drop(take);
                    return false;
                }
            }
        }
    }

    /// The voice that made a take is done with it. `rang_out` if nothing cut it short.
    pub(crate) fn kept(&mut self, take: u32, rang_out: bool) {
        let mut this = self.takes[take as usize];
        if this.frames == 0 || this.top == 0.0 {
            return self.drop(take);
        }
        self.unlink(take);
        let mut last = self.store.end(&this.reel);
        this.making = false;
        this.whole = rang_out || self.store.peak(last) <= this.top * RUNG_OUT;
        if this.whole {
            // (A one-shot is watched for a while after it has rung out.)
            self.store.cut(&mut this.reel, &this.heard.reel);
            (this.frames, last) = (this.heard.frames, this.heard.slot);
        }
        if this.gate != FOREVER && this.gate >= this.frames {
            this.gate = this.frames;
            this.gate_block = (this.frames - BLOCK as u32, last);
        }
        self.takes[take as usize] = this;
        self.link(take);
    }
}
