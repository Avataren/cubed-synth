//! What a chain is to be, as plain data, and what a player surely has of it: so a host knows
//! which effects it has to build.

use cubed_tracker::native::chain::{read_entry, write_entry};
use cubed_tracker::native::{Chain, NativeSong, Place, MAX_TRACKS};

use super::rack::ChainBox;
use super::unit::as_in_a_chain;
use super::MAX_CHAIN;
use crate::effects::{Effect, EffectKind};
use crate::songs::native_moves::TrackMoves;
use crate::songs::LiveControl;

/// What an effect that follows the level of a sound listens to.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum KeyOf {
    /// What it processes.
    #[default]
    Own,
    /// Another track: after its chain, before its fader.
    Track(u8),
    /// A track that is gone, or that hears this one. The effect does nothing then: a gate that
    /// heard silence would shut.
    Nothing,
}

impl KeyOf {
    /// The tracks are at other places, or gone.
    pub(super) fn move_track(&mut self, moves: &TrackMoves) {
        if let KeyOf::Track(track) = *self {
            *self = match moves.is_gone(track) {
                true => KeyOf::Nothing,
                false => KeyOf::Track(moves.to(track)),
            };
        }
    }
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

/// What a chain is to be: that of a document without what is not played.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ChainPlan {
    /// What the sound is lifted by before the first effect, in dB, and brought down again behind
    /// the last.
    pub input_db: f32,
    /// The whole chain is switched off.
    pub off: bool,
    /// Those over [`MAX_CHAIN`] are not played.
    pub effects: Vec<EffectPlan>,
}

/// How a player is brought from the chain it has to an edited one.
#[derive(Clone, Debug, PartialEq)]
pub enum ChainWay {
    /// Nothing is to be built: numbers and switches, each a control.
    Controls(Vec<LiveControl>),
    /// Effects come, go, change places or what they listen to: a block
    /// ([`SongFollow::chain`](crate::songs::SongFollow::chain)).
    Chain,
}

impl From<&Chain> for ChainPlan {
    fn from(chain: &Chain) -> ChainPlan {
        let effects = chain.effects.iter().filter_map(|e| {
            // (The sound goes past an effect that is not known here.)
            let mut set = Effect::new(EffectKind::from(e.kind()?));
            for (to, value) in set.params.iter_mut().zip(e.values()) {
                *to = value;
            }
            let key = match e.key.as_ref().map(|key| key.track) {
                None => KeyOf::Own,
                Some(Some(track)) => KeyOf::Track(track),
                Some(None) => KeyOf::Nothing,
            };
            Some(EffectPlan {
                id: e.id,
                set,
                off: e.off,
                key,
            })
        });
        ChainPlan {
            input_db: chain.input_db,
            off: chain.off,
            effects: effects.collect(),
        }
    }
}

/// The chains of a song that play something, in the order of its tracks, its own last.
pub fn chain_plans(song: &NativeSong) -> Vec<(Place, ChainPlan)> {
    let chains = song.studio.iter().flat_map(|studio| studio.chains.iter());
    let plans = chains.map(|(place, chain)| (place, ChainPlan::from(&**chain)));
    let plans = plans.filter(|(place, _)| match place {
        Place::Track(track) => (*track as usize) < MAX_TRACKS,
        Place::Song => true,
    });
    plans.filter(|(_, plan)| !plan.is_empty()).collect()
}

/// A chain by itself for a player in another thread, `None` for one that is gone: what a page
/// sends its worklet (`songChain`).
pub fn chain_bytes(place: Place, chain: Option<&Chain>) -> Vec<u8> {
    write_entry(place, chain).into_bytes()
}

/// Reads what [`chain_bytes`] wrote.
pub fn read_chain(bytes: &[u8]) -> Result<(Place, Option<Chain>), String> {
    let text = std::str::from_utf8(bytes).map_err(|e| format!("a chain is no text: {e}"))?;
    read_entry(text)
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

/// Which effects a player has in one of its chains, in their order: their numbers and kinds.
type Has = Vec<(u32, EffectKind)>;

/// What the chains of a player were given, kept by whoever edits its song.
#[derive(Clone, Debug, Default)]
pub struct ChainsGiven {
    tracks: [Has; MAX_TRACKS],
    song: Has,
}

/// A block that is to be built: a chain with the effects that the player has not got.
#[derive(Clone, Debug, PartialEq)]
pub struct ChainStep {
    place: Place,
    pub(super) plan: ChainPlan,
    /// The numbers of those effects.
    new: Vec<u32>,
    /// Something of what the player has fades out with it.
    leaves: bool,
}

impl ChainStep {
    pub fn place(&self) -> Place {
        self.place
    }

    /// Whether an effect is built for it.
    pub fn builds(&self) -> bool {
        !self.new.is_empty()
    }

    /// Whether something is to be fetched afterwards
    /// ([`FETCH_AFTER_SECONDS`](crate::songs::FETCH_AFTER_SECONDS)).
    pub fn leaves(&self) -> bool {
        self.leaves
    }

    /// The same for tracks that are at other places.
    pub(in crate::songs) fn move_tracks(&mut self, moves: &TrackMoves) {
        if let Place::Track(track) = &mut self.place {
            *track = moves.to(*track);
        }
        for effect in &mut self.plan.effects {
            effect.key.move_track(moves);
        }
    }

    /// **Allocates, and takes up to some milliseconds for a new effect.**
    pub fn build(&self, rate: f32) -> Box<ChainBox> {
        ChainBox::build(self.place, &self.plan, rate, &self.new)
    }
}

impl ChainsGiven {
    /// For a player that is built of this song.
    pub fn of_song(song: &NativeSong) -> ChainsGiven {
        let mut given = ChainsGiven::default();
        for (place, plan) in chain_plans(song) {
            given.step(place, &plan);
        }
        given
    }

    /// The player took its effects to where the tracks went.
    pub fn move_tracks(&mut self, moves: &TrackMoves) {
        moves.sort(&mut self.tracks);
    }

    fn has(&mut self, place: Place) -> Option<&mut Has> {
        match place {
            Place::Track(track) => self.tracks.get_mut(track as usize),
            Place::Song => Some(&mut self.song),
        }
    }

    /// The places the player has effects in.
    pub fn places(&self) -> impl Iterator<Item = Place> + '_ {
        let tracks = self.tracks.iter().enumerate();
        let tracks = tracks.filter(|(_, has)| !has.is_empty());
        let song = (!self.song.is_empty()).then_some(Place::Song);
        tracks.map(|(t, _)| Place::Track(t as u8)).chain(song)
    }

    /// The block that brings the player to `plan`, whatever it has; it is taken that it gets it.
    pub fn step(&mut self, place: Place, plan: &ChainPlan) -> ChainStep {
        let now: Has = plan.played().iter().map(|e| (e.id, e.set.kind)).collect();
        let had = self
            .has(place)
            .map(|has| std::mem::replace(has, now.clone()));
        let had = had.unwrap_or_default();
        let new = now.iter().filter(|e| !had.contains(e)).map(|e| e.0);
        // (Those that stay may only have others between them.)
        let mut stay = now.iter().filter(|e| had.contains(e));
        ChainStep {
            place,
            plan: plan.clone(),
            new: new.collect(),
            leaves: !had.iter().all(|e| stay.next() == Some(e)),
        }
    }

    /// The same in blocks that have one new effect each at most: where building runs on the
    /// audio thread, no render callback waits for two.
    pub fn steps(&mut self, place: Place, plan: &ChainPlan) -> Vec<ChainStep> {
        let had = self.has(place).cloned().unwrap_or_default();
        let is_new = |e: &EffectPlan| !had.contains(&(e.id, e.set.kind));
        let news = plan.played().iter().filter(|e| is_new(e)).count();
        let part = |most: usize| {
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
        let parts: Vec<_> = (1..=news.max(1)).map(part).collect();
        parts.iter().map(|part| self.step(place, part)).collect()
    }
}
