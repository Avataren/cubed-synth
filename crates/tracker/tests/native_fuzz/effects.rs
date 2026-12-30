//! Operations on the effects of tracks and of the song, good ones and others, and tracks that
//! move under them.

use cubed_dsp::chain_effects::{ChainCurve, ChainKind};
use cubed_tracker::native::edit::NativeDoc;
use serde_json::{json, Map, Value};

use super::{Rng, EDGES};

fn a_place(d: &NativeDoc, rng: &mut Rng, o: &mut Value) {
    if rng.one(5) {
        o["song"] = json!(true);
    } else {
        let one_too_many = usize::from(rng.one(9));
        o["channel"] = json!(rng.below(d.tracks().min(5) + one_too_many));
    }
}

/// The ids of the song's effects.
fn ids(d: &NativeDoc) -> Vec<u32> {
    let studio = d.model().studio.as_ref();
    let chains = studio.into_iter().flat_map(|s| s.chains.iter());
    chains
        .flat_map(|(_, c)| c.effects.iter().map(|e| e.id))
        .collect()
}

fn a_kind(rng: &mut Rng) -> ChainKind {
    if rng.one(3) {
        rng.of(&[ChainKind::Compressor, ChainKind::Gate])
    } else {
        rng.of(&ChainKind::ALL)
    }
}

/// Settings for a kind: most are allowed.
fn params(kind: ChainKind, rng: &mut Rng) -> Value {
    let mut out = Map::new();
    for _ in 0..rng.below(4) {
        let p = &kind.params()[rng.below(kind.params().len())];
        let v = match rng.below(12) {
            0 => json!(rng.of(&EDGES)),
            1 => Value::Null,
            2 => json!(p.default),
            3 => json!(p.min),
            4 => json!(p.max),
            5 if !p.options.is_empty() => json!(rng.of(p.options)),
            _ => {
                let v = p.min + (p.max - p.min) * rng.below(1001) as f32 / 1000.0;
                json!(if p.curve == ChainCurve::Step {
                    v.round()
                } else {
                    v
                })
            }
        };
        out.insert(p.key.to_owned(), v);
    }
    if rng.one(20) {
        out.insert("nothing".into(), json!(1));
    }
    Value::Object(out)
}

fn an_effect(d: &NativeDoc, rng: &mut Rng) -> Value {
    let kind = a_kind(rng);
    let mut o = json!({"kind": kind.name(), "params": params(kind, rng)});
    if rng.one(4) {
        o["off"] = json!(rng.one(2));
    }
    if (kind.takes_key() && rng.one(2)) || rng.one(20) {
        o["key"] = json!(rng.below(d.tracks().min(5)));
    }
    o
}

pub fn an_effect_op(d: &NativeDoc, rng: &mut Rng) -> Value {
    let ids = ids(d);
    let id = if ids.is_empty() || rng.one(20) {
        rng.of(&[0, 1, 9999])
    } else {
        rng.of(&ids)
    };
    let mut o = match rng.below(14) {
        0..=2 => {
            let mut o = an_effect(d, rng);
            o["op"] = json!("add_effect");
            if rng.one(4) {
                o["input_db"] = json!(rng.of(&[-24.0, -3.5, 0.0, 36.0, 37.0]));
            }
            o
        }
        3..=5 => {
            let place = d.model().studio.as_ref().and_then(|s| s.chains.find(id));
            let chain = place.and_then(|(p, at)| Some((d.model().chain(p)?, at)));
            let kind = chain.and_then(|(c, at)| c.effects[at].kind());
            let mut o = json!({"op": "set_effect", "id": id});
            if rng.one(2) || kind.is_none() {
                o["params"] = params(kind.unwrap_or(ChainKind::Delay), rng);
            }
            if rng.one(3) {
                o["off"] = json!(rng.one(2));
            }
            if rng.one(3) {
                o["key"] = rng.of(&[json!(false), json!(0), json!(1), json!(2), json!(3)]);
            }
            return o;
        }
        6 | 7 => {
            let mut o = json!({"op": "move_effect", "id": id, "copy": rng.one(3)});
            if rng.one(2) {
                a_place(d, rng, &mut o);
            }
            if rng.one(2) {
                o["at"] = json!(rng.below(5));
            }
            return o;
        }
        8 => return json!({"op": "remove_effect", "id": id}),
        9 | 10 => {
            let effects: Vec<Value> = (0..rng.of(&[0, 1, 2, 3, 8, 9]))
                .map(|_| an_effect(d, rng))
                .collect();
            let mut o = json!({"op": "set_chain", "effects": effects});
            if rng.one(2) {
                o["input_db"] = json!(rng.of(&[-24.0, 0.0, 0.1, 36.0]));
            }
            o
        }
        // The tracks move under them.
        11 | 12 => {
            let t = rng.below(d.tracks().min(5));
            return match rng.below(3) {
                0 => json!({"op": "move_track", "channel": t, "to": rng.below(d.tracks().min(5))}),
                1 if d.tracks() < 9 => json!({"op": "duplicate_track", "channel": t}),
                _ => json!({"op": "remove_track", "channel": t, "force": true}),
            };
        }
        _ => json!({"op": "edit_chain", "input_db": rng.of(&EDGES), "off": rng.one(2)}),
    };
    if o["op"] == "add_effect" && rng.one(2) {
        o["at"] = json!(rng.below(4));
    }
    a_place(d, rng, &mut o);
    o
}
