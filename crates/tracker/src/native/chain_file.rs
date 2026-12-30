//! The effects of a song as its file has them: see [`super::chain`].

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt::Write as _;
use std::sync::Arc;

use cubed_dsp::chain_effects::ChainKind;
use serde::ser::{Serialize, SerializeSeq, Serializer};
use serde_json::value::RawValue;
use serde_json::Value;

use super::chain::{
    Chain, ChainEffect, Chains, EffectWhat, Key, Loose, Place, MAX_CHAIN, MAX_CHAINS_BYTES,
    MAX_INPUT_DB, MAX_SONG_EFFECTS, MIN_INPUT_DB,
};
use super::clip::{number, push_extras, Kept, Raw, MAX_FILE_ID};
use super::model::{Extras, NativeSong};
use super::program::MAX_TRACKS;

// ------------------------------------------------------------------------------- reading

/// JSON text without the spaces between its values. `text` must be valid.
fn tight(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let (mut inside, mut escaped) = (false, false);
    for c in text.chars() {
        if inside {
            inside = escaped || c != '"';
            escaped = !escaped && c == '\\';
        } else if matches!(c, ' ' | '\n' | '\r' | '\t') {
            continue;
        } else {
            inside = c == '"';
        }
        out.push(c);
    }
    out
}

fn object(text: &str) -> Option<BTreeMap<String, &RawValue>> {
    serde_json::from_str(text).ok()
}

/// A track's number as a file has it.
fn track_number(v: Option<&Value>) -> Option<usize> {
    let v = v?.as_f64()?;
    (v.fract() == 0.0 && (0.0..MAX_TRACKS as f64).contains(&v)).then_some(v as usize)
}

/// A switch of a file; one that is none stays in `map`, and is off.
fn switch(map: &mut Extras, key: &str) -> bool {
    match map.get(key) {
        Some(Value::Bool(on)) => {
            let on = *on;
            map.remove(key);
            on
        }
        _ => false,
    }
}

impl Chains {
    /// The chains from the JSON text of `chains`. It takes any text: what cannot be read is kept.
    pub(crate) fn read(text: &str) -> Chains {
        let text = tight(text);
        let mut out = Chains::default();
        let whole = |why: Option<String>| Chains {
            whole: Some(Kept::new(&text, why)),
            ..Chains::default()
        };
        if text == "null" {
            return whole(None);
        }
        if text.len() > MAX_CHAINS_BYTES {
            return whole(Some(format!("more than {MAX_CHAINS_BYTES} bytes")));
        }
        let Ok(list) = serde_json::from_str::<Vec<&RawValue>>(&text) else {
            return whole(Some("it is no list".to_owned()));
        };
        let mut loose = Vec::new();
        for entry in list {
            let text = entry.get();
            match read_chain(text) {
                Ok((_, chain)) if chain.is_empty() => {
                    // (It may say something that is not known here.)
                    if !chain.extras.is_empty() {
                        out.kept.push(Kept::new(text, None));
                    }
                }
                Ok((Whose::Song, chain)) => match &mut out.song {
                    Some(first) => Arc::make_mut(first).append(chain),
                    None => out.song = Some(Arc::new(chain)),
                },
                Ok((Whose::Track(track, id), chain)) => loose.push(Loose { track, id, chain }),
                Err(why) => out.kept.push(Kept::new(text, why)),
            }
        }
        out.loose = Some(loose);
        out
    }

    /// Gives the chains that were read to the tracks they belong to, every effect that has none
    /// an id, and puts what is over the song's limit behind the others. Returns the next free id.
    fn settle(&mut self, tracks: &TrackIds) -> u32 {
        if let Some(loose) = self.loose.take() {
            let mut left = Vec::new();
            let mut chains: Vec<Option<Loose>> = Vec::new();
            chains.resize_with(tracks.count, || None);
            // Those that stand where they say come first.
            for l in loose {
                let at = l.track.filter(|&t| match &l.id {
                    Some(id) => tracks.is(t, id),
                    None => t < tracks.count,
                });
                match at {
                    Some(at) if chains[at].is_none() => chains[at] = Some(l),
                    at => left.push((at, l)),
                }
            }
            for (at, l) in left {
                match at.or_else(|| tracks.find(l.id.as_ref()?)) {
                    None => {} // Its track is gone.
                    Some(at) if at >= tracks.count => self.kept.push(l.kept()),
                    Some(at) => match &mut chains[at] {
                        Some(first) => first.chain.append(l.chain),
                        none => *none = Some(l),
                    },
                }
            }
            let read = |l: Option<Loose>| l.map(|l| Arc::new(l.chain));
            self.tracks = chains.into_iter().map(read).collect();
            for (_, chain) in self.iter_mut() {
                if chain.effects.iter().any(|e| e.key.is_some()) {
                    for key in Arc::make_mut(chain)
                        .effects
                        .iter_mut()
                        .flat_map(|e| &mut e.key)
                    {
                        tracks.align(key);
                    }
                }
            }
        }
        if self.tracks.len() > tracks.count {
            self.tracks.truncate(tracks.count);
        }
        let gone = |t: u8| (usize::from(t) < tracks.count).then_some(t);
        self.renumber_keys(gone, "");
        self.fit(tracks, || 0);
        self.tidy();
        self.number()
    }

    /// Whether some of it is over a limit, or was.
    pub(crate) fn is_over(&self) -> bool {
        let over = |c: &Chain| c.effects.len() > MAX_CHAIN || !c.rest.is_empty();
        self.count() > MAX_SONG_EFFECTS || self.iter().any(|(_, c)| over(c))
    }

    /// Holds to the limits: the tracks in their order, then the song, have what fits, and what
    /// does not stands behind it as text. One that comes back from there gets its id from `id`.
    fn fit(&mut self, tracks: &TrackIds, mut id: impl FnMut() -> u32) {
        if !self.is_over() {
            return;
        }
        let mut room = MAX_SONG_EFFECTS;
        for (place, chain) in self.iter_mut() {
            let most = room.min(MAX_CHAIN);
            if chain.effects.len() > most || !chain.rest.is_empty() {
                let chain = Arc::make_mut(chain);
                let read = |text: &Kept| {
                    let mut effect = read_effect(text.text(), place == Place::Song);
                    if let Some(key) = &mut effect.key {
                        tracks.align(key);
                    }
                    effect
                };
                let count = most.saturating_sub(chain.effects.len());
                for text in chain.rest.drain(..count.min(chain.rest.len())) {
                    chain.effects.push(read(&text).numbered(id()));
                }
                let over = chain.effects.split_off(most.min(chain.effects.len()));
                let text = |e: &ChainEffect| Kept::new(&effect_text(e, &tracks.first), None);
                chain.rest.splice(0..0, over.iter().map(text));
                // Those that only the song has no room for name the tracks as they are now.
                let near = MAX_CHAIN - chain.effects.len();
                for kept in chain.rest.iter_mut().take(near) {
                    *kept = text(&read(kept));
                }
            }
            room -= chain.effects.len();
        }
    }

    /// [`fit`](Chains::fit) after an edit of a song that has these tracks.
    #[cfg(feature = "native-edit")]
    pub(crate) fn fit_to(&mut self, song: &NativeSong, id: impl FnMut() -> u32) {
        self.fit(&TrackIds::of(song), id);
    }

    /// Gives the effects that need one an id. Returns the next free one.
    fn number(&mut self) -> u32 {
        let ids = || {
            self.iter()
                .flat_map(|(_, c)| c.effects.iter().map(|e| e.id))
        };
        let last = ids().filter(|id| *id < MAX_FILE_ID).max().unwrap_or(0);
        let mut next = last + 1;
        let mut seen = HashSet::new();
        if ids().all(|id| (1..MAX_FILE_ID).contains(&id) && seen.insert(id)) {
            return next;
        }
        seen.clear();
        for (_, chain) in self.iter_mut() {
            for e in &mut Arc::make_mut(chain).effects {
                if !(1..MAX_FILE_ID).contains(&e.id) || !seen.insert(e.id) {
                    *e = e.clone().numbered(next);
                    next += 1;
                }
            }
        }
        next
    }
}

impl Chain {
    /// The effects of a second chain for the same place stand behind those of the first.
    fn append(&mut self, second: Chain) {
        if self.rest.is_empty() {
            self.effects.extend(second.effects);
        } else {
            // (With their keys as the file has them: they are read again.)
            let texts = second.effects.iter().map(|e| effect_text(e, &[]));
            self.rest.extend(texts.map(|text| Kept::new(&text, None)));
        }
        self.rest.extend(second.rest);
    }
}

impl Loose {
    /// The text of a chain whose track is over the limit.
    fn kept(&self) -> Kept {
        let track = self.track.map(|t| format!("\"track\":{t}"));
        let id = self.id.as_deref();
        let id = id.map(|id| format!("\"id\":{}", Value::from(id)));
        let head: Vec<String> = track.into_iter().chain(id).collect();
        let why = format!("only the first {MAX_TRACKS} tracks have effects");
        Kept::new(&chain_text(&self.chain, &head.join(","), &[]), why)
    }
}

/// The tracks of a song by their ids. A file may have any number of tracks, so nothing here
/// searches them.
struct TrackIds<'a> {
    /// How many can have effects.
    count: usize,
    /// The id of each: the one of the first pattern that has the track.
    first: Vec<&'a str>,
    /// Every id a pattern has for one of them. (They agree but in a strange file.)
    all: HashSet<(usize, &'a str)>,
    /// The first track that has an id, among all there are.
    by_id: HashMap<&'a str, usize>,
}

impl<'a> TrackIds<'a> {
    fn of(song: &'a NativeSong) -> TrackIds<'a> {
        let (mut all, mut by_id) = (HashSet::new(), HashMap::new());
        for (t, track) in song
            .patterns
            .iter()
            .flat_map(|p| p.tracks.iter().enumerate())
        {
            let id = track.id.as_str();
            if t < MAX_TRACKS {
                all.insert((t, id));
            }
            let first = by_id.entry(id).or_insert(t);
            *first = t.min(*first);
        }
        TrackIds {
            // (A song without patterns has a track all the same.)
            count: song.track_count().clamp(1, MAX_TRACKS),
            first: song.track_ids(),
            all,
            by_id,
        }
    }

    fn is(&self, track: usize, id: &str) -> bool {
        self.all.contains(&(track, id))
    }

    /// The first track with this id. It may be one over the limit.
    fn find(&self, id: &str) -> Option<usize> {
        self.by_id.get(id).copied().filter(|_| !id.is_empty())
    }

    fn align(&self, key: &mut Key) {
        let there = |t: &u8| {
            let t = usize::from(*t);
            if key.id.is_empty() {
                t < self.count
            } else {
                self.is(t, &key.id)
            }
        };
        let at = key.track.filter(there);
        let found = || self.find(&key.id).filter(|&t| t < self.count);
        key.track = at.or_else(|| found().map(|t| t as u8));
        if key.track.is_some() {
            key.id = Arc::from("");
        }
    }
}

/// Whose chain an entry of the file is.
enum Whose {
    Song,
    Track(Option<usize>, Option<Arc<str>>),
}

/// A chain from its JSON text; an error says why it cannot be one.
fn read_chain(text: &str) -> Result<(Whose, Chain), String> {
    let mut raw = object(text).ok_or("a chain is no object")?;
    let effects = raw.remove("effects");
    let mut map = Extras::new();
    for (key, v) in raw {
        let v = serde_json::from_str(v.get()).map_err(|_| format!("'{key}' cannot be read"))?;
        map.insert(key, v);
    }
    let whose = if map.get("song") == Some(&Value::Bool(true)) {
        map.remove("song");
        Whose::Song
    } else {
        let track = track_number(map.get("track"));
        let id = map.get("id").and_then(Value::as_str).map(Arc::from);
        if track.is_none() && id.is_none() {
            return Err("a chain for a place that is not known here".to_owned());
        }
        map.remove("track");
        map.remove("id");
        Whose::Track(track, id)
    };
    let list = effects.and_then(|e| serde_json::from_str::<Vec<&RawValue>>(e.get()).ok());
    let list = list.ok_or("a chain has no list of effects")?;
    let song = matches!(whose, Whose::Song);
    let mut chain = Chain::default();
    for (i, effect) in list.iter().enumerate() {
        if i < MAX_CHAIN {
            chain.effects.push(read_effect(effect.get(), song));
        } else {
            chain.rest.push(Kept::new(effect.get(), None));
        }
    }
    if let Some(v) = map.get("input_db").and_then(Value::as_f64) {
        let held = v.clamp(MIN_INPUT_DB as f64, MAX_INPUT_DB as f64) as f32 + 0.0;
        if held == v as f32 {
            map.remove("input_db");
        }
        chain.input_db = held;
    }
    chain.off = switch(&mut map, "off");
    chain.extras = map;
    Ok((whose, chain))
}

/// An effect from its JSON text; one that is not known at this place is that text.
pub(crate) fn read_effect(text: &str, song: bool) -> ChainEffect {
    let id = |map: Option<&Extras>| {
        let id = map.and_then(|m| m.get("id")?.as_f64()).unwrap_or(0.0);
        let good = id.fract() == 0.0 && (1.0..MAX_FILE_ID as f64).contains(&id);
        if good {
            id as u32
        } else {
            0
        }
    };
    let map = match serde_json::from_str(text) {
        Ok(Value::Object(map)) => Some(map),
        _ => None,
    };
    let kept = |why: String| ChainEffect {
        id: id(map.as_ref()),
        what: EffectWhat::Kept(Kept::new(text, why)),
        ..ChainEffect::new(ChainKind::Eq)
    };
    let Some(mut map) = map.clone() else {
        return kept("it is no effect".to_owned());
    };
    let Some(name) = map.get("kind").and_then(Value::as_str) else {
        return kept("it does not say what it is".to_owned());
    };
    let Some(kind) = ChainKind::from_name(name) else {
        return kept("it is not known here".to_owned());
    };
    if !kind.place().allows(song) {
        return kept(wrong_place(song).to_owned());
    }
    let params = match map.remove("params") {
        Some(Value::Object(params)) => params,
        None | Some(Value::Null) => Extras::new(),
        Some(_) => return kept("its parameters are no object".to_owned()),
    };
    let mut effect = ChainEffect::new(kind);
    effect.id = id(Some(&map));
    map.remove("id");
    map.remove("kind");
    for (key, v) in params {
        let known = kind.param(&key);
        if let (Some(i), Some(v)) = (known, v.as_f64()) {
            let p = &kind.params()[i];
            effect.set(i, v.clamp(p.min as f64, p.max as f64) as f32);
            if effect.value(i) == v as f32 {
                continue;
            }
        }
        effect.odd.insert(key, v);
    }
    effect.off = switch(&mut map, "off");
    if kind.takes_key() {
        effect.key = match map.get("key") {
            None => None,
            Some(Value::Null | Value::Bool(false)) => {
                map.remove("key");
                None
            }
            // One that cannot be read hears nothing: what goes through the effect instead would
            // be another sound.
            Some(v) => {
                let key = read_key(v);
                if key.is_some() {
                    map.remove("key");
                }
                Some(key.unwrap_or_default())
            }
        };
    }
    effect.extras = map;
    effect
}

/// Why an effect cannot stand at the song's end, or on a track.
pub(crate) fn wrong_place(song: bool) -> &'static str {
    if song {
        "it can only stand on a track"
    } else {
        "it can only stand at the song's end"
    }
}

fn read_key(v: &Value) -> Option<Key> {
    let mut extras = v.as_object()?.clone();
    let track = track_number(extras.get("track")).map(|t| t as u8);
    let id = extras.get("id").and_then(Value::as_str).map(Arc::from);
    if track.is_none() && id.is_none() {
        return None;
    }
    extras.remove("track");
    extras.remove("id");
    Some(Key {
        track,
        id: id.unwrap_or_default(),
        extras,
    })
}

/// A chain by itself, for a player that is sent one: as the file has it, without the ids of tracks
/// that are there. [`read_entry`] reads it. `None`: the place has no chain any more.
pub fn write_entry(place: Place, chain: Option<&Chain>) -> String {
    let none = Chain::default();
    chain_text(chain.unwrap_or(&none), &place_text(place, &[]), &[])
}

/// A chain as [`write_entry`] wrote it: its tracks are the numbers it has. `None` for one without
/// effects.
pub fn read_entry(text: &str) -> Result<(Place, Option<Chain>), String> {
    let (whose, mut chain) = read_chain(text)?;
    let place = match whose {
        Whose::Song => Place::Song,
        Whose::Track(Some(t), _) => Place::Track(t as u8),
        Whose::Track(None, _) => return Err("a chain without the number of its track".to_owned()),
    };
    for key in chain.effects.iter_mut().flat_map(|e| &mut e.key) {
        if key.track.is_some() {
            key.id = Arc::from("");
        }
    }
    Ok((place, (!chain.is_empty()).then_some(chain)))
}

// ------------------------------------------------------------------------------- writing

/// `"track":3,"id":"T04"`; the id is left out where the song has none for it.
fn track_text(track: usize, ids: &[&str]) -> String {
    match ids.get(track) {
        Some(id) => format!("\"track\":{track},\"id\":{}", Value::from(*id)),
        None => format!("\"track\":{track}"),
    }
}

fn place_text(place: Place, ids: &[&str]) -> String {
    match place {
        Place::Track(t) => track_text(t as usize, ids),
        Place::Song => "\"song\":true".to_owned(),
    }
}

fn effect_text(e: &ChainEffect, ids: &[&str]) -> String {
    let (kind, params) = match &e.what {
        EffectWhat::Known { kind, params } => (kind, params),
        EffectWhat::Kept(kept) => return kept.text().to_owned(),
    };
    let mut out = format!("{{\"id\":{},\"kind\":\"{}\"", e.id, kind.name());
    if e.off {
        out.push_str(",\"off\":true");
    }
    // (One that could not be read is among the extras.)
    if let Some(key) = e.key.as_ref().filter(|_| !e.extras.contains_key("key")) {
        out.push_str(",\"key\":{");
        match key.track {
            // (Its id is known by the song, but while the file is read.)
            Some(t) if key.id.is_empty() => out.push_str(&track_text(t as usize, ids)),
            Some(t) => {
                let _ = write!(out, "\"track\":{t},\"id\":{}", Value::from(&*key.id));
            }
            None => {
                let _ = write!(out, "\"id\":{}", Value::from(&*key.id));
            }
        }
        push_extras(&mut out, &key.extras, &["track", "id"]);
        out.push('}');
    }
    out.push_str(",\"params\":{");
    let mut comma = "";
    for (i, v) in params {
        let name = kind.params()[*i as usize].key;
        if !e.odd.contains_key(name) {
            let _ = write!(out, "{comma}\"{name}\":{}", number(*v));
            comma = ",";
        }
    }
    for (name, v) in &e.odd {
        let _ = write!(out, "{comma}{}:{v}", Value::from(name.as_str()));
        comma = ",";
    }
    out.push('}');
    let own: &[&str] = if e.off {
        &["id", "kind", "params", "off"]
    } else {
        &["id", "kind", "params"]
    };
    push_extras(&mut out, &e.extras, own);
    out.push('}');
    out
}

/// A chain as the file has it; `head` says whose it is.
fn chain_text(chain: &Chain, head: &str, ids: &[&str]) -> String {
    let mut out = format!("{{{head}");
    if chain.input_db != 0.0 && !chain.extras.contains_key("input_db") {
        let _ = write!(out, ",\"input_db\":{}", number(chain.input_db));
    }
    if chain.off {
        out.push_str(",\"off\":true");
    }
    out.push_str(",\"effects\":[");
    let effects = chain.effects.iter().map(|e| effect_text(e, ids));
    let rest = chain.rest.iter().map(|k| k.text().to_owned());
    for (i, text) in effects.chain(rest).enumerate() {
        if i > 0 {
            out.push(',');
        }
        out.push_str(&text);
    }
    out.push(']');
    let own: &[&str] = if chain.off { &["off"] } else { &[] };
    push_extras(&mut out, &chain.extras, own);
    out.push('}');
    out
}

impl Chains {
    /// How much of [`MAX_CHAINS_BYTES`] it takes.
    #[cfg(feature = "native-edit")]
    pub(crate) fn text_len(&self, ids: &[&str]) -> usize {
        let chains = self.iter();
        let chains = chains.map(|(p, c)| chain_text(c, &place_text(p, ids), ids).len() + 1);
        chains.sum::<usize>() + self.kept.iter().map(|k| k.text().len() + 1).sum::<usize>() + 1
    }
}

/// The value of `chains`, with the ids of the song's tracks: a line for each chain.
pub(crate) struct ChainsOut<'a>(pub &'a Chains, pub &'a [&'a str]);

impl Serialize for ChainsOut<'_> {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let ChainsOut(chains, ids) = self;
        if let Some(whole) = &chains.whole {
            return whole.serialize(s);
        }
        let mut seq = s.serialize_seq(None)?;
        for (place, chain) in chains.iter() {
            seq.serialize_element(&Raw(chain_text(chain, &place_text(place, ids), ids)))?;
        }
        for kept in &chains.kept {
            seq.serialize_element(kept)?;
        }
        seq.end()
    }
}

impl NativeSong {
    /// Settles the chains, if there are some; the next free id of an effect.
    pub(crate) fn settle_chains(&mut self) -> u32 {
        let Some(studio) = &self.studio else { return 1 };
        if studio.chains.is_empty() {
            return 1;
        }
        let mut chains = studio.chains.clone();
        let next = chains.settle(&TrackIds::of(self));
        if chains != studio.chains {
            if let Some(studio) = &mut self.studio {
                Arc::make_mut(studio).chains = chains;
            }
        }
        next
    }
}
