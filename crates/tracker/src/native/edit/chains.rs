//! The edits of the effects of a track or of the song: added, set, moved, copied, taken out, a
//! whole chain replaced; and what a page reads of them. See [`crate::native::chain`].

use std::sync::Arc;

use cubed_dsp::chain_effects::{ChainCurve, ChainKind};
use serde_json::{json, Map, Value};

use super::changes::Changes;
use super::convert::lane_number;
use super::{fields, NativeDoc};
use crate::edit::json::{field, req_str, Res};
use crate::native::chain::{
    write_entry, Chain, ChainEffect, Chains, EffectWhat, Key, Place, MAX_CHAIN, MAX_CHAINS_BYTES,
    MAX_INPUT_DB, MAX_SONG_EFFECTS, MIN_INPUT_DB,
};
use crate::native::chain_file::{read_effect, wrong_place};
use crate::native::clip::{brief, Counters};

/// The most an edit lets the chains of a song take: what else changes in their text (an id, the
/// number of a track) stays below what is read again.
const MOST_BYTES: usize = MAX_CHAINS_BYTES - 16 * 1024;

fn too_much() -> String {
    format!("the effects of a song take at most {MOST_BYTES} bytes")
}

/// What an edit sets of an effect; what is `None` stays.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct EffectSet {
    /// By the parameter's number in [`ChainKind::params`]; `None`: back to its default.
    pub params: Vec<(usize, Option<f32>)>,
    pub off: Option<bool>,
    /// The track it listens to, or `Some(None)`: what goes through it.
    pub key: Option<Option<usize>>,
}

impl Chains {
    /// The chain at a place, made if there is none.
    fn chain_mut(&mut self, place: Place) -> &mut Chain {
        let slot = match place {
            Place::Song => &mut self.song,
            Place::Track(t) => {
                let t = t as usize;
                if self.tracks.len() <= t {
                    self.tracks.resize(t + 1, None);
                }
                &mut self.tracks[t]
            }
        };
        Arc::make_mut(slot.get_or_insert_default())
    }
}

// ------------------------------------------------------------------------------ the edits

/// Where in a list of `len` something goes: last, if nothing is said.
fn place_in(at: Option<usize>, len: usize) -> Res<usize> {
    match at {
        Some(at) if at > len => Err(format!("'at' {at} is not 0 to {len}")),
        at => Ok(at.unwrap_or(len)),
    }
}

fn check_kind(kind: ChainKind, place: Place) -> Res<()> {
    let song = place == Place::Song;
    if kind.place().allows(song) {
        return Ok(());
    }
    Err(format!("'{}': {}", kind.name(), wrong_place(song)))
}

fn check_input(input_db: Option<f32>) -> Res<()> {
    match input_db {
        Some(v) if !(MIN_INPUT_DB..=MAX_INPUT_DB).contains(&v) => Err(format!(
            "'input_db' {v} is not {MIN_INPUT_DB} to {MAX_INPUT_DB}"
        )),
        _ => Ok(()),
    }
}

impl NativeDoc {
    fn check_chain(&self, place: Place) -> Res<()> {
        match place {
            Place::Track(t) if usize::from(t) >= self.tracks() => Err(format!(
                "track {t} does not exist (the song has {}; tracks count from 0)",
                self.tracks()
            )),
            _ => Ok(()),
        }
    }

    fn chains(&self) -> Option<&Chains> {
        self.song.studio.as_ref().map(|s| &s.chains)
    }

    /// Refuses `more` effects where the song has no room for them.
    pub(super) fn room_for_effects(&self, more: usize) -> Res<()> {
        let count = self.chains().map_or(0, Chains::count);
        if more > 0 && count + more > MAX_SONG_EFFECTS {
            return Err(format!(
                "a song holds {MAX_SONG_EFFECTS} effects (it has {count})"
            ));
        }
        Ok(())
    }

    /// Refuses a copy of a track's effects where the song has no room for them.
    pub(super) fn room_for_copy(&self, track: usize) -> Res<()> {
        let (Some(chains), place) = (self.chains(), Place::Track(track as u8)) else {
            return Ok(());
        };
        let Some(chain) = chains.get(place) else {
            return Ok(());
        };
        self.room_for_effects(chain.effects.len())?;
        let size = chains.text_len(&self.song.track_ids()) + write_entry(place, Some(chain)).len();
        if size > MOST_BYTES {
            return Err(too_much());
        }
        Ok(())
    }

    fn find_effect(&self, id: u32) -> Res<(Place, usize)> {
        let there = self.chains().and_then(|c| c.find(id));
        there.ok_or_else(|| format!("the song has no effect {id}"))
    }

    fn effect(&self, id: u32) -> Res<&ChainEffect> {
        let (place, at) = self.find_effect(id)?;
        let chain = self.song.chain(place).ok_or("there is no chain")?;
        Ok(&chain.effects[at])
    }

    fn track_name(&self, track: usize) -> String {
        let there = self.song.patterns.iter().find_map(|p| p.tracks.get(track));
        match there.map(|t| t.name.as_str()) {
            Some(name) if !name.is_empty() => format!("'{name}' (track {track})"),
            _ => format!("track {track}"),
        }
    }

    /// Changes the chains, if what comes out is allowed.
    fn change_chains<T>(
        &mut self,
        f: impl FnOnce(&mut Chains, &mut Counters) -> Res<T>,
    ) -> Res<(T, Changes)> {
        let now = self.chains().cloned().unwrap_or_default();
        let mut next = now.clone();
        // An edit replaces chains of the file that cannot be read.
        next.whole = None;
        let mut counters = self.counters;
        let value = f(&mut next, &mut counters)?;
        if next.is_over() {
            next.fit_to(&self.song, || counters.effect());
        }
        next.tidy();
        let dead = now.order().dead;
        if let Some(id) = next.order().dead.iter().find(|id| !dead.contains(id)) {
            return Err(self.ring(&next, *id));
        }
        let ids = self.song.track_ids();
        let size = next.text_len(&ids);
        if size > MOST_BYTES && size > now.text_len(&ids) {
            return Err(too_much());
        }
        let changes = self.change_mix(|m| m.chains = next)?;
        self.counters.effect = counters.effect;
        Ok((value, changes))
    }

    /// Holds the chains to the limits anew after tracks changed: there may be room for more.
    pub(super) fn fit_chains(&mut self) -> Res<()> {
        let Some(now) = self.chains().filter(|c| c.is_over()) else {
            return Ok(());
        };
        let (mut next, mut counters) = (now.clone(), self.counters);
        next.fit_to(&self.song, || counters.effect());
        self.change_mix(|m| m.chains = next)?;
        self.counters.effect = counters.effect;
        Ok(())
    }

    /// Why effect `id` cannot listen to what it is to listen to.
    fn ring(&self, chains: &Chains, id: u32) -> String {
        let found = chains.find(id).and_then(|(place, at)| {
            let Place::Track(t) = place else { return None };
            let key = chains.get(place)?.effects[at].key.as_ref()?;
            Some((usize::from(t), usize::from(key.track?)))
        });
        match found {
            Some((t, k)) if t == k => format!(
                "an effect cannot listen to its own track, {}",
                self.track_name(t)
            ),
            Some((t, k)) => format!(
                "{} and {} cannot listen to each other",
                self.track_name(t.min(k)),
                self.track_name(t.max(k))
            ),
            None => "two tracks cannot listen to each other".to_owned(),
        }
    }

    /// Puts `set` into an effect.
    fn put(&self, effect: &mut ChainEffect, set: &EffectSet) -> Res<()> {
        let kind = effect.kind().ok_or_else(|| match effect.name() {
            name if name.is_empty() => "that is no effect known here".to_owned(),
            name => format!("the effect '{name}' is not known here and cannot be set"),
        })?;
        for &(index, value) in &set.params {
            let param = kind
                .params()
                .get(index)
                .ok_or_else(|| format!("'{}' has no parameter {index}", kind.name()))?;
            let value = value.unwrap_or(param.default);
            if param.sane(value) != value {
                return Err(format!(
                    "'{}' {value} is not {} to {}{}",
                    param.key,
                    param.min,
                    param.max,
                    if param.curve == ChainCurve::Step {
                        " and whole"
                    } else {
                        ""
                    }
                ));
            }
            effect.set(index, value);
        }
        if let Some(off) = set.off {
            effect.off = off;
            effect.extras.remove("off");
        }
        if let Some(key) = set.key {
            if let Some(track) = key {
                if !kind.takes_key() {
                    return Err(format!("'{}' does not listen to a track", kind.name()));
                }
                self.check_chain(Place::Track(u8::try_from(track).unwrap_or(u8::MAX)))?;
            }
            if effect.key.as_ref().map(|k| k.track.map(usize::from)) != key.map(Some) {
                effect.key = key.map(|track| Key {
                    track: Some(track as u8),
                    ..Key::default()
                });
                effect.extras.remove("key");
            }
        }
        Ok(())
    }

    /// Puts an effect into a chain, before the one that is `at` there (`None`: last).
    /// `input_db` is for a chain that had none yet. Returns the effect's id.
    pub fn add_effect(
        &mut self,
        place: Place,
        at: Option<usize>,
        kind: ChainKind,
        set: &EffectSet,
        input_db: Option<f32>,
    ) -> Res<(u32, Changes)> {
        self.check_chain(place)?;
        check_kind(kind, place)?;
        check_input(input_db)?;
        self.room_for_effects(1)?;
        let mut effect = ChainEffect::new(kind);
        self.put(&mut effect, set)?;
        self.change_chains(|chains, counters| {
            let chain = chains.chain_mut(place);
            if let Some(input) = input_db {
                if !chain.is_empty() {
                    return Err(
                        "'input_db' goes with the first effect of a chain (edit_chain sets it later)"
                            .to_owned(),
                    );
                }
                chain.input_db = input + 0.0;
            }
            let at = place_in(at, chain.effects.len())?;
            check_room(chain)?;
            let id = counters.effect();
            chain.effects.insert(at, effect.numbered(id));
            Ok(id)
        })
    }

    /// Changes what `set` names of an effect.
    pub fn set_effect(&mut self, id: u32, set: &EffectSet) -> Res<Changes> {
        let (place, at) = self.find_effect(id)?;
        let mut effect = self.effect(id)?.clone();
        self.put(&mut effect, set)?;
        let ((), changes) = self.change_chains(|chains, _| {
            chains.chain_mut(place).effects[at] = effect;
            Ok(())
        })?;
        Ok(changes)
    }

    /// Moves an effect (or a copy of it) so that it is the one `at` in its chain, or in that of
    /// another `place` (`None`: last). Returns its id: a copy has one of its own.
    pub fn move_effect(
        &mut self,
        id: u32,
        place: Option<Place>,
        at: Option<usize>,
        copy: bool,
    ) -> Res<(u32, Changes)> {
        let (from, was) = self.find_effect(id)?;
        let to = place.unwrap_or(from);
        self.check_chain(to)?;
        let mut effect = self.effect(id)?.clone();
        if let (EffectWhat::Kept(kept), true) = (&effect.what, from != to) {
            // It may be one that only stood in the wrong place.
            effect = read_effect(kept.text(), to == Place::Song);
            effect = effect.numbered(id);
        }
        if let Some(kind) = effect.kind() {
            check_kind(kind, to)?;
        }
        if copy {
            self.room_for_effects(1)?;
        }
        self.change_chains(|chains, counters| {
            if !copy {
                chains.chain_mut(from).effects.remove(was);
            }
            let chain = chains.chain_mut(to);
            let at = place_in(at, chain.effects.len())?;
            if copy || from != to {
                check_room(chain)?;
            }
            let id = if copy { counters.effect() } else { id };
            chain.effects.insert(at, effect.numbered(id));
            Ok(id)
        })
    }

    /// Takes an effect out.
    pub fn remove_effect(&mut self, id: u32) -> Res<Changes> {
        let (place, at) = self.find_effect(id)?;
        let ((), changes) = self.change_chains(|chains, _| {
            chains.chain_mut(place).effects.remove(at);
            Ok(())
        })?;
        Ok(changes)
    }

    /// Replaces a chain by these effects (none: it goes). Its input and its switch stay as they
    /// are unless they are given. Returns the ids of the effects.
    pub fn set_chain(
        &mut self,
        place: Place,
        effects: &[(ChainKind, EffectSet)],
        input_db: Option<f32>,
        off: Option<bool>,
    ) -> Res<(Vec<u32>, Changes)> {
        self.check_chain(place)?;
        check_input(input_db)?;
        if effects.len() > MAX_CHAIN {
            return Err(format!("a chain holds {MAX_CHAIN} effects"));
        }
        let mut made = Vec::with_capacity(effects.len());
        for (i, (kind, set)) in effects.iter().enumerate() {
            let mut effect = ChainEffect::new(*kind);
            check_kind(*kind, place)
                .and_then(|()| self.put(&mut effect, set))
                .map_err(|e| format!("effect {i}: {e}"))?;
            made.push(effect);
        }
        let held = self.song.chain(place).map_or(0, |c| c.effects.len());
        self.room_for_effects(made.len().saturating_sub(held))?;
        self.change_chains(|chains, counters| {
            let was = chains.chain_mut(place);
            let next = Chain {
                input_db: input_db.map_or(was.input_db, |v| v + 0.0),
                off: off.unwrap_or(was.off),
                effects: made
                    .into_iter()
                    .map(|e| e.numbered(counters.effect()))
                    .collect(),
                ..Chain::default()
            };
            let ids = next.effects.iter().map(|e| e.id).collect();
            *was = next;
            Ok(ids)
        })
    }

    /// Sets the input of a chain and its switch.
    pub fn edit_chain(
        &mut self,
        place: Place,
        input_db: Option<f32>,
        off: Option<bool>,
    ) -> Res<Changes> {
        self.check_chain(place)?;
        check_input(input_db)?;
        if self.song.chain(place).is_none() {
            return Err("there are no effects there yet".to_owned());
        }
        let ((), changes) = self.change_chains(|chains, _| {
            let chain = chains.chain_mut(place);
            if let Some(input) = input_db {
                chain.input_db = input + 0.0;
                chain.extras.remove("input_db");
            }
            if let Some(off) = off {
                chain.off = off;
                chain.extras.remove("off");
            }
            Ok(())
        })?;
        Ok(changes)
    }

    // ----- what a page reads --------------------------------------------------------------

    /// The effects at a place, if there are some: `{"input_db", "off", "effects": [{"id", "kind",
    /// "off", "key"?, "params", "unknown"?}], "problem"?}`. `key` is the track the effect listens
    /// to, -1 for one that is gone. `params` has what is not at its default. An `unknown` effect
    /// passes the sound through; it can be moved, copied and taken out, not set. `problem` says
    /// what of the file is not played as it stands there.
    pub fn chain_json(&self, place: Place) -> Option<Value> {
        let chain = self.song.chain(place)?;
        let effects = chain.effects.iter().map(|e| {
            let mut v = json!({"id": e.id, "kind": e.name(), "off": e.off, "params": {}});
            if let Some(key) = &e.key {
                v["key"] = json!(key.track.map_or(-1, i64::from));
            }
            match &e.what {
                EffectWhat::Known { kind, params } => {
                    for (i, value) in params {
                        v["params"][kind.params()[*i as usize].key] = lane_number(*value);
                    }
                }
                EffectWhat::Kept(_) => v["unknown"] = json!(true),
            }
            v
        });
        let mut v = json!({
            "input_db": lane_number(chain.input_db),
            "off": chain.off,
            "effects": effects.collect::<Vec<_>>(),
        });
        let problems = self.chains()?.problems(place);
        if !problems.is_empty() {
            v["problem"] = json!(problems.join("; "));
        }
        Some(v)
    }

    /// The chains as [`mix`](Self::mix) has them.
    pub(super) fn put_chains(&self, mix: &mut Value) {
        let Some(chains) = self.chains() else { return };
        for (place, _) in chains.iter() {
            let chain = self.chain_json(place);
            match place {
                Place::Song => mix["chain"] = json!(chain),
                Place::Track(t) => mix["tracks"][t as usize]["chain"] = json!(chain),
            }
        }
        if let Some(why) = chains.unread() {
            mix["problem"] = json!(why);
        }
    }

    /// What is wrong with the effects, for `validate`.
    pub(super) fn effect_problems(&self) -> Vec<String> {
        let Some(chains) = self.chains() else {
            return Vec::new();
        };
        let mut out: Vec<String> = chains.unread().into_iter().collect();
        for (place, _) in chains.iter() {
            let at = match place {
                Place::Track(t) => format!("track {t}"),
                Place::Song => "the song's end".to_owned(),
            };
            let problems = chains.problems(place).into_iter();
            out.extend(problems.map(|p| format!("{at}: {p}")));
        }
        out
    }

    // ----- as operations ------------------------------------------------------------------

    pub(super) fn op_add_effect(&mut self, op: &Value) -> Res<Value> {
        fields::only(
            op,
            &[
                "channel", "song", "kind", "at", "params", "off", "key", "input_db",
            ],
        )?;
        let place = needed_place(op)?;
        let kind = kind_of(op)?;
        let set = set_of(kind, op)?;
        let input = fields::opt_number(op, "input_db", MIN_INPUT_DB, MAX_INPUT_DB)?;
        let at = fields::opt_index(op, "at")?;
        let (id, changes) = self.add_effect(place, at, kind, &set, input)?;
        Ok(json!({"id": id, "changed": changes.to_json()}))
    }

    pub(super) fn op_set_effect(&mut self, op: &Value) -> Res<Value> {
        fields::only(op, &["id", "params", "off", "key"])?;
        let id = effect_id(op)?;
        let effect = self.effect(id)?;
        // (One that is not known is refused by what it is, whatever is set.)
        let set = match effect.kind() {
            Some(kind) => set_of(kind, op)?,
            None => EffectSet::default(),
        };
        if effect.kind().is_some()
            && ["params", "off", "key"]
                .iter()
                .all(|k| field(op, k).is_none())
        {
            return Err("set_effect needs 'params', 'off' or 'key'".to_owned());
        }
        let changes = self.set_effect(id, &set)?;
        Ok(json!({"changed": changes.to_json()}))
    }

    pub(super) fn op_move_effect(&mut self, op: &Value) -> Res<Value> {
        fields::only(op, &["id", "at", "channel", "song", "copy"])?;
        let copy = fields::opt_switch(op, "copy")?.unwrap_or(false);
        let (place, at) = (opt_place(op)?, fields::opt_index(op, "at")?);
        if place.is_none() && at.is_none() && !copy {
            return Err("move_effect needs 'at', 'channel' or 'song'".to_owned());
        }
        let (id, changes) = self.move_effect(effect_id(op)?, place, at, copy)?;
        Ok(json!({"id": id, "changed": changes.to_json()}))
    }

    pub(super) fn op_remove_effect(&mut self, op: &Value) -> Res<Value> {
        fields::only(op, &["id"])?;
        let changes = self.remove_effect(effect_id(op)?)?;
        Ok(json!({"changed": changes.to_json()}))
    }

    pub(super) fn op_set_chain(&mut self, op: &Value) -> Res<Value> {
        fields::only(op, &["channel", "song", "effects", "input_db", "off"])?;
        let place = needed_place(op)?;
        if field(op, "effects").is_none() {
            return Err("'effects' is needed (a list; an empty one clears the chain)".to_owned());
        }
        let mut effects = Vec::new();
        for (i, v) in fields::list(op, "effects")?.iter().enumerate() {
            effects.push(effect_of(v).map_err(|e| format!("effect {i}: {e}"))?);
        }
        let input = fields::opt_number(op, "input_db", MIN_INPUT_DB, MAX_INPUT_DB)?;
        let off = fields::opt_switch(op, "off")?;
        let (ids, changes) = self.set_chain(place, &effects, input, off)?;
        Ok(json!({"ids": ids, "changed": changes.to_json()}))
    }

    pub(super) fn op_edit_chain(&mut self, op: &Value) -> Res<Value> {
        fields::only(op, &["channel", "song", "input_db", "off"])?;
        let input = fields::opt_number(op, "input_db", MIN_INPUT_DB, MAX_INPUT_DB)?;
        let off = fields::opt_switch(op, "off")?;
        if input.is_none() && off.is_none() {
            return Err("edit_chain needs 'input_db' or 'off'".to_owned());
        }
        let changes = self.edit_chain(needed_place(op)?, input, off)?;
        Ok(json!({"changed": changes.to_json()}))
    }
}

fn check_room(chain: &Chain) -> Res<()> {
    if chain.effects.len() >= MAX_CHAIN {
        return Err(format!("a chain holds {MAX_CHAIN} effects"));
    }
    Ok(())
}

// ------------------------------------------------------------------------ reading fields

/// The place an operation names, if it does: `channel`, or `song: true`.
fn opt_place(op: &Value) -> Res<Option<Place>> {
    let song = fields::opt_switch(op, "song")?.unwrap_or(false);
    match (fields::opt_index(op, "channel")?, song) {
        (Some(_), true) => Err("it is either a 'channel' or the 'song'".to_owned()),
        (None, true) => Ok(Some(Place::Song)),
        // (What is over a u8 is no track either, and is refused as that.)
        (Some(t), false) => Ok(Some(Place::Track(u8::try_from(t).unwrap_or(u8::MAX)))),
        (None, false) => Ok(None),
    }
}

fn needed_place(op: &Value) -> Res<Place> {
    opt_place(op)?.ok_or_else(|| "'channel' is needed, or 'song': true".to_owned())
}

fn effect_id(op: &Value) -> Res<u32> {
    Ok(fields::req_whole(op, "id", 1, u32::MAX as i64)? as u32)
}

fn kind_of(op: &Value) -> Res<ChainKind> {
    let name = req_str(op, "kind")?;
    ChainKind::from_name(name).ok_or_else(|| {
        let names = ChainKind::ALL.into_iter().filter(|k| k.offered());
        let names: Vec<&str> = names.map(ChainKind::name).collect();
        format!(
            "there is no effect '{name}' (there are {})",
            names.join(", ")
        )
    })
}

/// `params`, `off` and `key` of an operation or of an effect in a list.
fn set_of(kind: ChainKind, op: &Value) -> Res<EffectSet> {
    let none = Map::new();
    let params = match field(op, "params") {
        None => &none,
        Some(Value::Object(map)) => map,
        Some(Value::Array(list)) if list.is_empty() => &none,
        Some(v) => return Err(format!("'params' must be an object, not {}", brief(v))),
    };
    let params = params.iter().map(|(name, v)| param_of(kind, name, v));
    Ok(EffectSet {
        params: params.collect::<Res<_>>()?,
        off: fields::opt_switch(op, "off")?,
        key: match field(op, "key") {
            None => None,
            Some(Value::Bool(false)) => Some(None),
            Some(_) => Some(fields::opt_index(op, "key")?),
        },
    })
}

/// A parameter by its name, and its value: a number, the name of an option, or null or false for
/// its default.
fn param_of(kind: ChainKind, name: &str, v: &Value) -> Res<(usize, Option<f32>)> {
    let index = kind.param(name).ok_or_else(|| {
        let names: Vec<&str> = kind.params().iter().map(|p| p.key).collect();
        format!(
            "'{}' has no parameter '{name}' (it has {})",
            kind.name(),
            names.join(", ")
        )
    })?;
    let param = &kind.params()[index];
    let what = format!("'{name}'");
    let value = match v {
        Value::Null | Value::Bool(false) => return Ok((index, None)),
        Value::String(option) if !param.options.is_empty() => {
            let at = param.options.iter().position(|o| o == option);
            at.ok_or_else(|| format!("{what} is one of {}", param.options.join(", ")))? as f32
        }
        v if param.curve == ChainCurve::Step => {
            fields::whole_of(&what, v, param.min as i64, param.max as i64)? as f32
        }
        v => fields::number_of(&what, v, param.min, param.max)?,
    };
    Ok((index, Some(value)))
}

/// An effect of a list. (It may be one that `mix` said: its `id` says nothing here.)
fn effect_of(v: &Value) -> Res<(ChainKind, EffectSet)> {
    let map = v
        .as_object()
        .ok_or_else(|| format!("{} is no effect ({{kind, params, off, key}})", brief(v)))?;
    fields::only_of("an effect", map, &["kind", "params", "off", "key", "id"])?;
    let kind = kind_of(v)?;
    Ok((kind, set_of(kind, v)?))
}
