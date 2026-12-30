//! The effects on a native song's tracks and on the song: chains of them.
//!
//! ```text
//! engines of a track -> sum -> chain -> strip (level, pan) -+-> song sum
//!                                                           +-> reverb, chorus -> song sum
//! song sum -> Gxx -> the song's level -> its chain -> its soft limiter -> loudness -> click
//! ```
//!
//! A chain stands before its track's fader: what a compressor or an amplifier does is not to
//! change when the fader moves, and the sends take the finished sound. A track without a chain is
//! played as if there were no such thing as this: its engines go through the strip one by one and
//! are added in the order they have. A song without one costs nothing for it and is the same to
//! the bit.
//!
//! # What an effect hears
//!
//! One that follows the level of a sound can listen to another track: to what comes out of that
//! track's chain, before its fader, in the same block. So the tracks are played in an order in
//! which each comes behind those it listens to. A ring (two that listen to each other) is broken
//! at the later of its effects. That one does nothing, as does one whose track is gone.
//!
//! # Edits
//!
//! Numbers and switches are controls ([`LiveControl::Effect`](super::LiveControl::Effect) and its
//! neighbours). Anything else is a [`ChainBox`], built off the audio thread, which takes over what
//! runs in the one before it, tails and all: new effects fade in, those that are gone fade out,
//! one that changes its place does both. What is not used any more goes back to be freed.
//!
//! # Rest
//!
//! An effect that is fed silence sleeps once nothing is left in it. Mute and solo are in the
//! voices, before the chain, so what rings in it rings on; only what would go on for ever is let
//! go of after some seconds.

mod order;
mod plan;
mod rack;
mod row;
#[cfg(test)]
mod tests;
mod unit;
mod watch;

use cubed_dsp::Beat;
use cubed_tracker::native::chain::MAX_CHAIN;
use cubed_tracker::native::MAX_TRACKS;

pub use cubed_tracker::native::Place;
pub(super) use plan::ChainsGiven;
pub use plan::{
    chain_bytes, chain_plans, read_chain, ChainPlan, ChainStep, ChainWay, EffectPlan, KeyOf,
};
pub use rack::ChainBox;
pub(super) use row::Row;

use super::native_bank::VoiceBank;
use super::native_moves::TrackMoves;
use super::native_strips::TrackStrips;
use crate::midi::sends::peak;
use crate::midi::BLOCK;
use crate::song_meters::MeterCells;
use rack::{Around, Keys};
use unit::Sound;
use watch::Watched;

/// Input below this is silence to an effect.
const SILENT_IN: f32 = 1e-7;
/// So is output below this (-100 dB).
const SILENT_OUT: f32 = 1e-5;
/// No sound is louder than this (+120 dBFS): what is comes from something broken.
const ABSURD: f32 = 1e6;

/// What another track listens to: a track's sound before its fader.
struct Tap {
    sound: Sound,
    level: f32,
}

struct Taps(Box<[Tap]>);

impl Keys for Taps {
    fn key(&self, track: u8) -> Option<(&Sound, f32)> {
        let tap = self.0.get(track as usize)?;
        Some((&tap.sound, tap.level))
    }
}

/// What the player knows of the song while a block is made.
pub(super) struct Now<'a> {
    pub beat: &'a Beat,
    /// The transport runs.
    pub running: bool,
    /// The tracks that are heard, a bit each.
    pub audible: u32,
}

/// All chains of a player. Nothing after [`new`](Self::new) allocates.
pub(super) struct Chains {
    rate: f32,
    tracks: [Option<Box<ChainBox>>; MAX_TRACKS],
    song: Option<Box<ChainBox>>,
    /// The tracks that others listen to, a bit each, and what is heard of them.
    listened: u32,
    taps: Taps,
    /// Those that something was written to in this block.
    tapped: u32,
    /// The tracks that have a chain, those that are listened to before those that listen.
    order: [u8; MAX_TRACKS],
    count: usize,
    /// The tracks whose chains were heard in the last block, and those that are not asleep.
    heard: u32,
    awake: u32,
    /// The tracks whose engines made a sound in this block, and those of which it is known that
    /// they made none in the last one.
    fed: u32,
    quiet: u32,
    watched: Option<Watched>,
}

impl Chains {
    pub fn new(rate: f32) -> Chains {
        let silence = |_| Tap {
            sound: ([0.0; BLOCK], [0.0; BLOCK]),
            level: 0.0,
        };
        Chains {
            rate,
            tracks: [const { None }; MAX_TRACKS],
            song: None,
            listened: 0,
            taps: Taps((0..MAX_TRACKS).map(silence).collect()),
            tapped: 0,
            order: [0; MAX_TRACKS],
            count: 0,
            fed: 0,
            quiet: 0,
            heard: 0,
            awake: 0,
            watched: None,
        }
    }

    /// Whether there is any chain.
    pub fn any(&self) -> bool {
        self.count > 0 || self.song.is_some()
    }

    /// Whether anything of a track's sound goes through here.
    pub fn any_track(&self) -> bool {
        self.count > 0 || self.listened != 0
    }

    pub fn has_track(&self, track: usize) -> bool {
        self.tracks.get(track).is_some_and(Option::is_some)
    }

    pub fn has_song(&self) -> bool {
        self.song.is_some()
    }

    /// The tracks whose chains are to have their strips written.
    pub fn awake_tracks(&self) -> u32 {
        self.awake
    }

    /// The tracks whose chains were heard in the last block.
    pub fn sounding_tracks(&self) -> u32 {
        self.heard
    }

    fn at(&mut self, place: Place) -> Option<&mut Option<Box<ChainBox>>> {
        match place {
            Place::Track(track) => self.tracks.get_mut(track as usize),
            Place::Song => Some(&mut self.song),
        }
    }

    fn chain(&mut self, place: Place) -> Option<&mut ChainBox> {
        self.at(place)?.as_deref_mut()
    }

    // ----- edits ------------------------------------------------------------

    /// Puts a chain in, with all of it there from the first sound on: before the player plays.
    pub fn open_with(&mut self, chain: Box<ChainBox>) {
        let at = chain.place;
        if let Some(place) = self.at(at) {
            *place = Some(chain);
        }
        self.sort();
        if let Some(chain) = self.chain(at) {
            chain.rack.settle();
        }
    }

    /// Takes a chain and gives back what can be freed. Neither allocates nor frees.
    pub fn deliver(&mut self, mut chain: Box<ChainBox>) -> Option<Box<ChainBox>> {
        let at = chain.place;
        let quiet = matches!(at, Place::Track(t) if self.quiet.unbounded_shr(t as u32) & 1 == 1);
        let Some(place) = self.at(at) else {
            return Some(chain);
        };
        let old = place.take();
        // Over silence it is there at once. The first note may come before the next block.
        let settles = quiet && old.as_ref().is_none_or(|old| !old.rack.is_awake());
        let done = match old {
            Some(old) => chain.take_over(old),
            None => None,
        };
        *place = Some(chain);
        self.sort();
        if let Some(chain) = self.chain(at).filter(|_| settles) {
            chain.rack.settle();
        }
        done
    }

    /// The tracks are at other places, and their effects with them.
    pub fn move_tracks(&mut self, moves: &TrackMoves) {
        moves.sort(&mut self.tracks);
        for (t, chain) in self.tracks.iter_mut().enumerate() {
            if let Some(chain) = chain {
                chain.place = Place::Track(t as u8);
                chain.rack.move_keys(moves);
                if moves.left_over() >> t & 1 == 1 {
                    chain.rack.end();
                }
            }
        }
        if let Some(chain) = &mut self.song {
            chain.rack.move_keys(moves);
        }
        if let Some(watched) = &mut self.watched {
            if let Place::Track(track) = &mut watched.place {
                *track = moves.to(*track);
            }
        }
        (self.heard, self.awake) = (moves.mask(self.heard), moves.mask(self.awake));
        self.quiet = moves.mask(self.quiet);
        self.sort();
    }

    /// A chain that is not used any more, or what has faded out of one, to be freed elsewhere.
    pub fn spent(&mut self) -> Option<Box<ChainBox>> {
        let mut places = self.tracks.iter_mut().chain([&mut self.song]);
        let done = places.find_map(|place| {
            let chain = place.as_mut()?;
            match chain.is_done() {
                true => place.take(),
                false => chain.spent(),
            }
        });
        drop(places);
        if done.is_some() {
            self.sort();
        }
        done
    }

    pub fn set_param(&mut self, place: Place, id: u32, param: u8, value: f32) {
        if let Some(chain) = self.chain(place) {
            chain.rack.set_param(id, param, value);
        }
    }

    pub fn set_off(&mut self, place: Place, id: u32, off: bool) {
        if let Some(chain) = self.chain(place) {
            chain.rack.set_off(id, off);
        }
    }

    pub fn set_head(&mut self, place: Place, input_db: f32, off: bool) {
        if let Some(chain) = self.chain(place) {
            chain.rack.set_head(input_db, off);
        }
    }

    /// Whose effects are shown, and behind which of them the sound is kept.
    pub fn watch(&mut self, what: Option<(Place, u32)>, cells: &MeterCells) {
        self.watched = what.map(|(place, id)| Watched::new(place, id));
        cells.watch(what.is_some());
    }

    /// Lets what an effect listens to be heard in its place; `None`: of none.
    pub fn listen(&mut self, id: Option<u32>) {
        let places = self.tracks.iter_mut().chain([&mut self.song]).flatten();
        places.for_each(|chain| chain.rack.listen(id));
    }

    /// Works out who listens to whom, and the order the tracks are played in.
    fn sort(&mut self) {
        // By track: those it listens to. Not over a ring.
        let mut hears = [0u32; MAX_TRACKS];
        self.listened = 0;
        for t in 0..MAX_TRACKS {
            let Some(chain) = &mut self.tracks[t] else {
                continue;
            };
            let listened = &mut self.listened;
            chain.rack.set_keys(|key| match key {
                KeyOf::Track(track) if (track as usize) < MAX_TRACKS => {
                    if reaches(&hears, track, t as u8) {
                        return KeyOf::Nothing;
                    }
                    hears[t] |= 1 << track;
                    *listened |= 1 << track;
                    key
                }
                KeyOf::Track(_) => KeyOf::Nothing,
                key => key,
            });
        }
        if let Some(song) = &mut self.song {
            let listened = &mut self.listened;
            song.rack.set_keys(|key| match key {
                KeyOf::Track(track) if (track as usize) < MAX_TRACKS => {
                    *listened |= 1 << track;
                    key
                }
                KeyOf::Track(_) => KeyOf::Nothing,
                key => key,
            });
        }
        let has = |t: usize| self.tracks[t].is_some();
        let mut left = (0..MAX_TRACKS).fold(0u32, |mask, t| mask | (has(t) as u32) << t);
        self.count = 0;
        while left != 0 {
            // (There is always one, for there is no ring.)
            let ready = |t: &usize| left >> t & 1 == 1 && hears[*t] & left & !(1 << t) == 0;
            let next = (0..MAX_TRACKS).find(ready);
            let next = next.unwrap_or(left.trailing_zeros() as usize);
            self.order[self.count] = next as u8;
            self.count += 1;
            left &= !(1 << next);
        }
    }

    // ----- a block ----------------------------------------------------------

    /// An engine's block before the strip of its track, `level` its loudest sample. True: the
    /// track has a chain, and it is taken in; else it is to go on its way, though another
    /// track may have heard it.
    pub fn collect(
        &mut self,
        track: usize,
        sends: (f32, f32),
        left: &[f32; BLOCK],
        right: &[f32; BLOCK],
        level: f32,
    ) -> bool {
        self.fed |= ((level > SILENT_IN) as u32) << (track & 31);
        if let Some(chain) = self.tracks.get_mut(track).and_then(Option::as_mut) {
            chain.bus.add(sends, left, right, level);
            return true;
        }
        if self.listened >> (track & 31) & 1 == 1 {
            let tap = &mut self.taps.0[track];
            if self.tapped >> track & 1 == 0 {
                tap.sound = (*left, *right);
                tap.level = level;
            } else {
                for i in 0..BLOCK {
                    tap.sound.0[i] += left[i];
                    tap.sound.1[i] += right[i];
                }
                tap.level = peak(&tap.sound.0, &tap.sound.1);
            }
            self.tapped |= 1 << track;
        }
        false
    }

    /// Sends what was collected through the chains and the strips, over what is there. The
    /// strips are written.
    pub fn run_tracks(
        &mut self,
        now: &Now,
        strips: &mut TrackStrips,
        bank: &mut VoiceBank,
        left: &mut [f32; BLOCK],
        right: &mut [f32; BLOCK],
    ) {
        (self.heard, self.awake) = (0, 0);
        let mut moved = false;
        for i in 0..self.count {
            let track = self.order[i] as usize;
            let Some(chain) = &mut self.tracks[track] else {
                continue;
            };
            let ChainBox { rack, bus, .. } = &mut **chain;
            let fed = bus.fed;
            let shares = bus.shares(self.rate);
            let input = if fed { cleaned(&mut bus.sound) } else { 0.0 };
            let around = Around {
                rate: self.rate,
                beat: now.beat,
                lets_go: !now.running || now.audible >> track & 1 == 0,
            };
            let place = Place::Track(track as u8);
            let watched = self.watched.as_mut().filter(|w| w.place == place);
            let level = rack.run(&mut bus.sound, input, &around, &self.taps, watched, |_| {});
            let sounds = fed || level > 0.0;
            if sounds && self.listened >> track & 1 == 1 {
                self.taps.0[track] = Tap {
                    sound: bus.sound,
                    level,
                };
                self.tapped |= 1 << track;
            }
            if sounds {
                strips.place_between(track, shares, &mut bus.sound.0, &mut bus.sound.1);
                for i in 0..BLOCK {
                    left[i] += bus.sound.0[i];
                    right[i] += bus.sound.1[i];
                }
                let level = peak(&bus.sound.0, &bus.sound.1);
                bank.add_to_track(track, &bus.sound.0, &bus.sound.1, level);
                bus.sound.0.fill(0.0);
                bus.sound.1.fill(0.0);
            }
            bus.fed = false;
            self.heard |= ((level > SILENT_OUT) as u32) << track;
            self.awake |= (rack.is_awake() as u32) << track;
            moved |= chain.tidy();
        }
        if moved {
            self.sort();
        }
    }

    /// Sends the song through its chain, if it has one. `behind` is its soft limiter.
    pub fn run_song(&mut self, now: &Now, sound: &mut Sound, mut behind: impl FnMut(&mut Sound)) {
        let Some(chain) = &mut self.song else {
            behind(sound);
            return;
        };
        let input = cleaned(sound);
        let around = Around {
            rate: self.rate,
            beat: now.beat,
            lets_go: !now.running,
        };
        let watched = self.watched.as_mut();
        let watched = watched.filter(|w| w.place == Place::Song);
        chain
            .rack
            .run(sound, input, &around, &self.taps, watched, behind);
        if chain.tidy() {
            self.sort();
        }
    }

    /// The block is over. `told`: every track's sound was [collected](Self::collect) in it.
    pub fn next_block(&mut self, cells: &MeterCells, told: bool) {
        self.quiet = if told { !self.fed } else { 0 };
        self.fed = 0;
        for track in 0..MAX_TRACKS {
            if self.tapped >> track & 1 == 1 {
                let tap = &mut self.taps.0[track];
                (tap.sound, tap.level) = (([0.0; BLOCK], [0.0; BLOCK]), 0.0);
            }
        }
        self.tapped = 0;
        if let Some(watched) = &mut self.watched {
            watched.show(cells);
        }
    }
}

/// Whether `from` hears `to`, by way of others too, or is it.
fn reaches(hears: &[u32; MAX_TRACKS], from: u8, to: u8) -> bool {
    let mut seen = 1u32 << from;
    loop {
        let more = (0..MAX_TRACKS).filter(|t| seen >> t & 1 == 1);
        let more = more.fold(seen, |mask, t| mask | hears[t]);
        if more == seen {
            return seen >> to & 1 == 1;
        }
        seen = more;
    }
}

/// The loudest sample of a block. What is garbage in it is made silence: an effect would keep it
/// for good.
fn cleaned(sound: &mut Sound) -> f32 {
    let level = peak(&sound.0, &sound.1);
    if level <= ABSURD {
        return level;
    }
    for x in sound.0.iter_mut().chain(&mut sound.1) {
        // (False for what is no number as well.)
        let sane = x.abs() <= ABSURD;
        if !sane {
            *x = 0.0;
        }
    }
    peak(&sound.0, &sound.1)
}
