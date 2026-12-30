//! The effects of a song's tracks and of the song itself: `data.studio.chains`.
//!
//! ```jsonc
//! "chains": [
//!   {"track":3,"id":"T04","input_db":-6.5,"off":true,"effects":[
//!     {"id":7,"kind":"equalizer","params":{"mid1_gain":-3}},
//!     {"id":9,"kind":"compressor","off":true,"key":{"track":0,"id":"T01"},"params":{}}]},
//!   {"song":true,"input_db":2.1,"effects":[..]}]
//! ```
//!
//! What an effect is called and what it can be set to is in [`cubed_dsp::chain_effects`]. A file
//! has the parameters that are not at their default. A chain without effects is not written.
//!
//! **Places.** A track is named by its number and by its id. A version of this program that does
//! not know of chains writes them back as they were while the tracks move, so on reading the id
//! decides: a chain belongs to the track it names if the number agrees, else to the track that has
//! the id, and goes when there is none. The same holds for the track an effect listens to
//! ([`Key`]), but that one stays, and hears nothing. In memory only the number counts.
//!
//! **Nothing here can make a studio unreadable**, for the faders would go with it. What is wrong
//! stops where it is: an effect of an unknown kind, or that is no effect, is text that is kept,
//! passes the sound through and is written back; so is a chain of an unknown place. A value that is
//! outside its range is played inside it and written back as it was, until somebody sets it; one
//! that is no number is played at its default. What is over a limit is kept behind the others and
//! not played.
//!
//! An effect's id is unique in the song, so that a control, and one day a lane, can name it
//! wherever it stands.

use std::sync::Arc;

use cubed_dsp::chain_effects::ChainKind;
use serde_json::Value;

pub use super::chain_file::{read_entry, write_entry};
use super::clip::{brief, Kept};
use super::model::{Extras, NativeSong};
use super::program::MAX_TRACKS;

/// The most effects at one place.
pub const MAX_CHAIN: usize = 8;
/// The most effects of a song, those that are switched off too.
pub const MAX_SONG_EFFECTS: usize = 48;
/// The limits of [`Chain::input_db`].
pub const MIN_INPUT_DB: f32 = -24.0;
pub const MAX_INPUT_DB: f32 = 36.0;
/// The most that all chains take in a file, counted without spaces.
pub const MAX_CHAINS_BYTES: usize = 256 * 1024;
/// How much of an unknown name is shown.
const MAX_NAME: usize = 64;

/// Whose chain it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Place {
    /// From 0.
    Track(u8),
    /// The song's, at its end.
    Song,
}

/// All chains of a song.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Chains {
    /// By track; it ends with the last one that has a chain.
    pub tracks: Vec<Option<Arc<Chain>>>,
    pub song: Option<Arc<Chain>>,
    /// Chains whose place is not known here, or whose track is over the limit.
    pub kept: Vec<Kept>,
    /// What the file has when that is no list of chains, or too long. The first edit of a chain
    /// replaces it.
    pub whole: Option<Kept>,
    /// The chains of tracks as they were read: [`settle`](Chains::settle) gives them to the tracks.
    #[doc(hidden)]
    pub loose: Option<Vec<Loose>>,
}

/// A chain that was read, and which track it says it belongs to.
#[doc(hidden)]
#[derive(Clone, Debug, PartialEq)]
pub struct Loose {
    pub(super) track: Option<usize>,
    pub(super) id: Option<Arc<str>>,
    pub(super) chain: Chain,
}

/// The effects at one place, in the order the sound goes through them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Chain {
    /// Gain before the first effect, in dB; its inverse stands behind the last.
    pub input_db: f32,
    /// The sound goes past all of it.
    pub off: bool,
    pub effects: Vec<ChainEffect>,
    /// Effects over a limit: not played, and written back behind the others.
    pub rest: Vec<Kept>,
    pub extras: Extras,
}

/// An effect of a chain.
#[derive(Clone, Debug, PartialEq)]
pub struct ChainEffect {
    /// Unique in the song; 0 only before the song has numbered it.
    pub id: u32,
    pub off: bool,
    /// It listens to another track and not to what goes through it.
    pub key: Option<Key>,
    pub what: EffectWhat,
    /// Parameters of the file that are not played as they stand there: unknown ones, and values
    /// that are none or out of range. They are written back.
    pub odd: Extras,
    pub extras: Extras,
}

#[derive(Clone, Debug, PartialEq)]
pub enum EffectWhat {
    Known {
        kind: ChainKind,
        /// What is not at its default, by the parameter's number, in that order.
        params: Vec<(u8, f32)>,
    },
    /// Not known here: the sound goes through. The text says its id, too.
    Kept(Kept),
}

/// The track an effect listens to.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Key {
    /// `None`: that track is gone (or not understood), and there is nothing to hear.
    pub track: Option<u8>,
    /// The id of a track that is gone. (Of one that is there the song knows it.)
    pub id: Arc<str>,
    pub extras: Extras,
}

/// Which tracks' chains run when.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Order {
    /// The tracks that have a chain; one that others listen to comes before them.
    pub tracks: Vec<u8>,
    /// Effects that close a ring (A listens to B, B to A): they hear nothing. Only a file can
    /// have one: no edit makes it.
    pub dead: Vec<u32>,
}

// ------------------------------------------------------------------------------ the model

impl ChainEffect {
    /// An effect with every parameter at its default, without an id.
    pub fn new(kind: ChainKind) -> ChainEffect {
        ChainEffect {
            id: 0,
            off: false,
            key: None,
            what: EffectWhat::Known {
                kind,
                params: Vec::new(),
            },
            odd: Extras::new(),
            extras: Extras::new(),
        }
    }

    /// What it is, if that is known here.
    pub fn kind(&self) -> Option<ChainKind> {
        match &self.what {
            EffectWhat::Known { kind, .. } => Some(*kind),
            EffectWhat::Kept(_) => None,
        }
    }

    /// The name of its kind, known or not; what is no effect at all has none.
    pub fn name(&self) -> String {
        #[derive(serde::Deserialize)]
        struct Named {
            kind: String,
        }
        match &self.what {
            EffectWhat::Known { kind, .. } => kind.name().to_owned(),
            EffectWhat::Kept(k) => serde_json::from_str::<Named>(k.text())
                .map(|n| n.kind.chars().take(MAX_NAME).collect())
                .unwrap_or_default(),
        }
    }

    /// The value of parameter `index`; 0 if there is none.
    pub fn value(&self, index: usize) -> f32 {
        let EffectWhat::Known { kind, params } = &self.what else {
            return 0.0;
        };
        let set = params.iter().find(|(i, _)| *i as usize == index);
        set.map(|(_, v)| *v)
            .or_else(|| kind.params().get(index).map(|p| p.default))
            .unwrap_or(0.0)
    }

    /// The values of all parameters, in the order of [`ChainKind::params`].
    pub fn values(&self) -> impl Iterator<Item = f32> + '_ {
        let count = self.kind().map_or(0, |k| k.params().len());
        (0..count).map(|i| self.value(i))
    }

    /// Sets parameter `index`, held to its range. Nothing happens if there is none.
    pub fn set(&mut self, index: usize, value: f32) {
        let EffectWhat::Known { kind, params } = &mut self.what else {
            return;
        };
        let Some(param) = kind.params().get(index) else {
            return;
        };
        // (Never -0.)
        let value = param.sane(value) + 0.0;
        self.odd.remove(param.key);
        params.retain(|(i, _)| *i as usize != index);
        if value != param.default {
            let at = params.partition_point(|(i, _)| (*i as usize) < index);
            params.insert(at, (index as u8, value));
        }
    }

    /// The same effect under another id.
    pub fn numbered(mut self, id: u32) -> ChainEffect {
        if self.id == id {
            return self;
        }
        if let EffectWhat::Kept(kept) = &mut self.what {
            if let Ok(Value::Object(mut map)) = serde_json::from_str(kept.text()) {
                map.insert("id".into(), id.into());
                *kept = Kept::new(
                    &Value::Object(map).to_string(),
                    kept.why().map(str::to_owned),
                );
            }
        }
        self.id = id;
        self
    }

    /// What of it is not played as the file has it.
    fn problems(&self) -> Vec<String> {
        let EffectWhat::Known { kind, .. } = &self.what else {
            let EffectWhat::Kept(kept) = &self.what else {
                return Vec::new();
            };
            return vec![kept.why().unwrap_or("it is not known here").to_owned()];
        };
        let odd = self.odd.iter().map(|(name, v)| match kind.param(name) {
            Some(i) => {
                let p = &kind.params()[i];
                format!("{name} {} is not {} to {}", brief(v), p.min, p.max)
            }
            None => format!("it has no parameter '{name}'"),
        });
        odd.collect()
    }
}

impl Chain {
    /// Whether there is nothing in it to write.
    pub fn is_empty(&self) -> bool {
        self.effects.is_empty() && self.rest.is_empty()
    }

    /// Roughly the memory it takes.
    #[cfg(feature = "native-edit")]
    pub(crate) fn bytes(&self) -> usize {
        let odd = |e: &Extras| e.len() * 64;
        let effects = self.effects.iter().map(|e| {
            let what = match &e.what {
                EffectWhat::Known { params, .. } => params.len() * 8,
                EffectWhat::Kept(k) => k.text().len(),
            };
            size_of::<ChainEffect>() + what + odd(&e.odd) + odd(&e.extras)
        });
        let rest = self.rest.iter().map(|k| 48 + k.text().len());
        size_of::<Chain>() + effects.sum::<usize>() + rest.sum::<usize>() + odd(&self.extras)
    }
}

impl Chains {
    /// Whether there is nothing to write.
    pub fn is_empty(&self) -> bool {
        *self == Chains::default()
    }

    pub fn get(&self, place: Place) -> Option<&Arc<Chain>> {
        match place {
            Place::Track(t) => self.tracks.get(t as usize)?.as_ref(),
            Place::Song => self.song.as_ref(),
        }
    }

    /// Every chain with its place: the tracks in their order, then the song.
    pub fn iter(&self) -> impl Iterator<Item = (Place, &Arc<Chain>)> {
        let tracks = self.tracks.iter().enumerate();
        tracks
            .filter_map(|(t, c)| Some((Place::Track(t as u8), c.as_ref()?)))
            .chain(self.song.iter().map(|c| (Place::Song, c)))
    }

    pub(crate) fn iter_mut(&mut self) -> impl Iterator<Item = (Place, &mut Arc<Chain>)> {
        let tracks = self.tracks.iter_mut().enumerate();
        tracks
            .filter_map(|(t, c)| Some((Place::Track(t as u8), c.as_mut()?)))
            .chain(self.song.iter_mut().map(|c| (Place::Song, c)))
    }

    /// How many effects the song has, those over a limit not counted.
    pub fn count(&self) -> usize {
        self.iter().map(|(_, c)| c.effects.len()).sum()
    }

    /// Where the effect `id` stands: its place, and which one there.
    pub fn find(&self, id: u32) -> Option<(Place, usize)> {
        self.iter().find_map(|(place, chain)| {
            let at = chain.effects.iter().position(|e| e.id == id)?;
            Some((place, at))
        })
    }

    /// In which order the tracks' chains run. See [`Order`].
    pub fn order(&self) -> Order {
        // Bit k of `hears[t]`: track t listens to track k.
        let mut hears = [0u32; MAX_TRACKS];
        fn reaches(hears: &[u32; MAX_TRACKS], from: usize, to: usize) -> bool {
            let (mut seen, mut next) = (0u32, 1u32 << from);
            while next & !seen != 0 {
                let t = (next & !seen).trailing_zeros() as usize;
                seen |= 1 << t;
                next |= hears[t];
            }
            seen & (1 << to) != 0
        }
        let mut order = Order::default();
        let mut waiting = Vec::new();
        for (place, chain) in self.iter() {
            let Place::Track(t) = place else { continue };
            waiting.push(t);
            for e in &chain.effects {
                let Some(k) = e.key.as_ref().and_then(|k| k.track) else {
                    continue;
                };
                if reaches(&hears, k as usize, t as usize) {
                    order.dead.push(e.id);
                } else {
                    hears[t as usize] |= 1 << k;
                }
            }
        }
        while !waiting.is_empty() {
            let left = waiting.iter().fold(0u32, |m, t| m | 1 << t);
            // One that listens to nobody who still waits: there is one, for there are no rings.
            let ready = |t: &u8| hears[*t as usize] & left == 0;
            let at = waiting.iter().position(ready).unwrap_or(0);
            order.tracks.push(waiting.remove(at));
        }
        order
    }

    /// What of the chain at `place` is not played as the file has it, for a person to read.
    pub fn problems(&self, place: Place) -> Vec<String> {
        let Some(chain) = self.get(place) else {
            return Vec::new();
        };
        let dead = self.order().dead;
        let mut out = Vec::new();
        for (key, v) in &chain.extras {
            if matches!(key.as_str(), "input_db" | "off") {
                out.push(format!("{key} {} cannot be used", brief(v)));
            }
        }
        for (at, e) in chain.effects.iter().enumerate() {
            let name = match e.name() {
                name if name.is_empty() => format!("effect {}", at + 1),
                name => format!("effect {} ({name})", at + 1),
            };
            let mut say = |what: String| out.push(format!("{name}: {what}"));
            e.problems().into_iter().for_each(&mut say);
            if dead.contains(&e.id) {
                say("the track it listens to listens to this one".to_owned());
            }
            for (key, v) in &e.extras {
                if matches!(key.as_str(), "key" | "off") {
                    say(format!("{key} {} cannot be used", brief(v)));
                }
            }
        }
        if !chain.rest.is_empty() {
            out.push(format!(
                "{} more than a place ({MAX_CHAIN}) or the song ({MAX_SONG_EFFECTS}) can have: kept and not played",
                chain.rest.len()
            ));
        }
        out
    }

    /// What of all of it cannot be read, beside what [`problems`](Chains::problems) says.
    pub fn unread(&self) -> Option<String> {
        if let Some(why) = self.whole.as_ref().and_then(Kept::why) {
            return Some(format!("the song's effects cannot be read ({why})"));
        }
        let why = self.kept.iter().find_map(Kept::why)?;
        Some(format!("some of the song's effects cannot be read ({why})"))
    }

    /// Whose track an effect listens to when the tracks are numbered anew: `to` says where each
    /// is now; `None`, it is gone, and had this `id`.
    pub(crate) fn renumber_keys(&mut self, to: impl Fn(u8) -> Option<u8>, id: &str) {
        for (_, chain) in self.iter_mut() {
            let moves = |e: &ChainEffect| {
                let track = e.key.as_ref().and_then(|k| k.track);
                track.is_some_and(|t| to(t) != Some(t))
            };
            if !chain.effects.iter().any(moves) {
                continue;
            }
            for e in &mut Arc::make_mut(chain).effects {
                if let Some(key) = &mut e.key {
                    if let Some(t) = key.track {
                        key.track = to(t);
                        key.id = Arc::from(if key.track.is_none() { id } else { "" });
                    }
                }
            }
        }
    }

    /// Drops chains without effects.
    pub(crate) fn tidy(&mut self) {
        let empty = |c: &Option<Arc<Chain>>| c.as_ref().is_some_and(|c| c.is_empty());
        for c in self.tracks.iter_mut().chain([&mut self.song]) {
            if empty(c) {
                *c = None;
            }
        }
        while self.tracks.last().is_some_and(Option::is_none) {
            self.tracks.pop();
        }
    }
}

// ------------------------------------------------------------------------------ the song's

impl NativeSong {
    /// The id of each track: that of the first pattern which has the track.
    pub fn track_ids(&self) -> Vec<&str> {
        let mut ids = Vec::new();
        for p in &self.patterns {
            // (Those that no pattern before it has.)
            ids.extend(p.tracks.iter().skip(ids.len()).map(|t| t.id.as_str()));
        }
        ids
    }

    /// The effects at a place, if it has some.
    pub fn chain(&self, place: Place) -> Option<&Arc<Chain>> {
        self.studio.as_ref()?.chains.get(place)
    }
}
