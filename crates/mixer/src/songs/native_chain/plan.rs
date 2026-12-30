//! What a chain is to be, as plain data, and what a player surely has of it: so a host knows
//! which effects it has to build.

use cubed_tracker::native::{NativeSong, MAX_TRACKS};

use super::rack::ChainBox;
use super::unit::as_in_a_chain;
use super::{Place, MAX_CHAIN};
use crate::effects::{Effect, EffectKind};
use crate::songs::LiveControl;

/// What an effect that follows the level of a sound listens to.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum KeyOf {
    /// What it processes.
    #[default]
    Own,
    /// Another track: after its chain, before its fader.
    Track(u8),
    /// A track that is gone. It hears silence, and turns nothing down.
    Nothing,
}

/// One effect of a [`ChainPlan`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EffectPlan {
    /// Its number in the song, which no other effect has. By it the player knows an effect that
    /// it has already, wherever it stands.
    pub id: u32,
    pub set: Effect,
    pub off: bool,
    pub key: KeyOf,
}

/// What a chain is to be. More than [`MAX_CHAIN`] effects are not played.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ChainPlan {
    /// What the sound is lifted by before the first effect, in dB, and brought down again behind
    /// the last.
    pub input_db: f32,
    /// The whole chain is switched off.
    pub off: bool,
    pub effects: Vec<EffectPlan>,
}

/// How far a chain may lift or lower what comes in.
pub const INPUT_DB: (f32, f32) = (-24.0, 36.0);

/// How a player is brought from the chain it has to an edited one.
#[derive(Clone, Debug, PartialEq)]
pub enum ChainWay {
    /// Nothing is to be built: numbers and switches, each a control.
    Controls(Vec<LiveControl>),
    /// Effects come, go, change places or what they listen to: a block
    /// ([`ChainsGiven::build`]).
    Chain,
}

impl ChainPlan {
    pub fn is_empty(&self) -> bool {
        self.effects.is_empty()
    }

    /// The effects there is room for.
    pub fn played(&self) -> &[EffectPlan] {
        &self.effects[..self.effects.len().min(MAX_CHAIN)]
    }

    /// The tracks its effects listen to, a bit each.
    pub fn keys(&self) -> u32 {
        let keys = self.played().iter().map(|e| match e.key {
            KeyOf::Track(track) if (track as usize) < MAX_TRACKS => 1 << track,
            _ => 0,
        });
        keys.fold(0, |mask, key| mask | key)
    }

    /// What brings a player that has `was` in this place to this one.
    pub fn way_from(&self, was: &ChainPlan, place: Place) -> ChainWay {
        let (now, was_played) = (self.played(), was.played());
        let same = |(now, was): (&EffectPlan, &EffectPlan)| {
            (now.id, now.set.kind, now.key) == (was.id, was.set.kind, was.key)
        };
        if now.len() != was_played.len() || !now.iter().zip(was_played).all(same) {
            return ChainWay::Chain;
        }
        let mut controls = Vec::new();
        if (self.input_db, self.off) != (was.input_db, was.off) {
            controls.push(LiveControl::ChainHead {
                place,
                input_db: self.input_db,
                off: self.off,
            });
        }
        for (now, was) in now.iter().zip(was_played) {
            let (set, before) = (as_in_a_chain(now.set), as_in_a_chain(was.set));
            for param in 0..set.kind.params().len() {
                if set.params[param] != before.params[param] {
                    controls.push(LiveControl::Effect {
                        place,
                        id: now.id,
                        param: param as u8,
                        value: set.params[param],
                    });
                }
            }
            if now.off != was.off {
                controls.push(LiveControl::EffectOff {
                    place,
                    id: now.id,
                    off: now.off,
                });
            }
        }
        ChainWay::Controls(controls)
    }
}

/// The chains of a song, in the order of its tracks, its own last.
pub fn chain_plans(song: &NativeSong) -> Vec<(Place, ChainPlan)> {
    let _ = song;
    Vec::new()
}

/// Which effects a player has in one of its chains: their numbers and kinds.
type Has = Vec<(u32, EffectKind)>;

/// What the chains of a player were given, kept by whoever edits its song.
#[derive(Clone, Debug, Default)]
pub struct ChainsGiven {
    tracks: [Has; MAX_TRACKS],
    song: Has,
}

impl ChainsGiven {
    fn has(&mut self, place: Place) -> Option<&mut Has> {
        match place {
            Place::Track(track) => self.tracks.get_mut(track as usize),
            Place::Song => Some(&mut self.song),
        }
    }

    /// The player was built with this chain.
    pub fn note(&mut self, place: Place, plan: &ChainPlan) {
        if let Some(has) = self.has(place) {
            *has = plan.played().iter().map(|e| (e.id, e.set.kind)).collect();
        }
    }

    /// Whether the player has effects in this place.
    pub fn any(&self, place: Place) -> bool {
        match place {
            Place::Track(track) => self
                .tracks
                .get(track as usize)
                .is_some_and(|h| !h.is_empty()),
            Place::Song => !self.song.is_empty(),
        }
    }

    /// The way from the chain the player has to `plan`, in steps that ask for one new effect
    /// each at most: where building runs on the audio thread, no block waits for two. The last
    /// is `plan`. A chain that goes is one without effects.
    pub fn steps(&mut self, place: Place, plan: &ChainPlan) -> Vec<ChainPlan> {
        let has = self.has(place).map(|has| has.clone()).unwrap_or_default();
        let is_new = |e: &EffectPlan| !has.contains(&(e.id, e.set.kind));
        let news = plan.played().iter().filter(|e| is_new(e)).count();
        let step = |most: usize| {
            let mut room = most;
            let effects = plan.played().iter().filter(|e| {
                let takes = !is_new(e) || room > 0;
                room = room.saturating_sub(is_new(e) as usize);
                takes
            });
            ChainPlan {
                effects: effects.copied().collect(),
                ..*plan
            }
        };
        (1..=news.max(1)).map(step).collect()
    }

    /// Builds the block that brings the player to `plan`, with the effects in it that the player
    /// has not got, and takes it that the block is delivered (`SongData::Chain`). **Allocates,
    /// and takes up to some milliseconds for a new effect.**
    pub fn build(&mut self, place: Place, plan: &ChainPlan, rate: f32) -> Box<ChainBox> {
        let had = self.has(place).map(std::mem::take).unwrap_or_default();
        self.note(place, plan);
        ChainBox::build(place, plan, rate, |e| !had.contains(&(e.id, e.set.kind)))
    }
}
