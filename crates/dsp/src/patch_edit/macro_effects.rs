//! Macros that move parameters of effects: `synthState.macros.effects`, a list of
//! `{"macroIndex", "targetId", "param", "from", "to"}`. With the macro at 0 the parameter is at
//! `from`, at 1 at `to` (which may be the smaller), along the parameter's own curve between them.
//!
//! A parameter belongs to one macro at most. Its own value stays in the patch as it was and
//! counts again when the route is gone. A patch without a route has no such key, and a reader that
//! does not know the key leaves the parameters at their own values.

use super::*;
use crate::audio_engine::patch::macro_effects_of;
pub use crate::audio_engine::patch::MacroEffect;

const KEY: &str = "effects";
/// The most routes a patch may have.
const MOST: usize = 32;

impl PatchDoc {
    /// The parameters of effects that macros move.
    pub fn macro_effects(&self) -> Vec<MacroEffect> {
        macro_effects_of(&self.root["synthState"]["macros"][KEY])
    }

    /// Where a macro has a parameter of an effect as the patch stands, if one moves it.
    pub fn macro_effect_value(&self, target: &str, key: &str) -> Option<f32> {
        let mut routes = self.macro_effects().into_iter();
        let route = routes.find(|r| r.target_id == target && r.param == key)?;
        let (_, spec) = self.effect_param(target, key).ok()?;
        let [from, to] = route.ends.map(|end| spec.position(spec.sanitize(end)));
        let at = self.macro_values()[route.macro_index].clamp(0.0, 1.0);
        Some(spec.value_at(from + (to - from) * at))
    }

    /// An effect's parameter: its number and what it is.
    fn effect_param(&self, target: &str, key: &str) -> Res<(u16, &'static ParamSpec)> {
        let node = self
            .effects()
            .into_iter()
            .find(|effect| effect.id == target)
            .ok_or_else(|| format!("no such effect '{target}'"))?;
        let spec = node_spec(&node.type_name).ok_or("an effect of an unknown type")?;
        let index = spec
            .param_index(key)
            .ok_or_else(|| no_param_message(spec, key))?;
        Ok((index as u16, &spec.params[index]))
    }

    /// Gives a parameter of an effect to macro `index`: at `from` with the macro at 0, at `to` with
    /// it at 1. It takes the place of the route the parameter has. Returns what a running synth is
    /// told.
    pub fn set_macro_effect(
        &mut self,
        index: usize,
        target: &str,
        key: &str,
        from: f64,
        to: f64,
    ) -> Res<[ParamEdit; 3]> {
        if index >= MACRO_COUNT {
            return Err(format!("there are {MACRO_COUNT} macros, not {}", index + 1));
        }
        let (param, spec) = self.effect_param(target, key)?;
        let kind = self.node_type(target).unwrap_or_default();
        if !catalog::macro_moves(&kind, spec) {
            return Err(format!("a macro cannot move '{key}' without a click"));
        }
        let ends = [spec.check(&json!(from))?, spec.check(&json!(to))?];
        let node = node_key(target).ok_or("an effect without a number")?;
        let edits = ParamEdit::macro_route(node, param, index, [&ends[0], &ends[1]].map(to_f32));
        let [from, to] = ends;
        let route = json!({
            "macroIndex": index, "targetId": target, "param": key, "from": from, "to": to,
        });
        let macros = self.macros_mut();
        if !macros.get(KEY).is_some_and(Value::is_array) {
            macros.insert(KEY.into(), json!([]));
        }
        let routes = macros[KEY].as_array_mut().expect("a list");
        match routes.iter().position(|r| is_of(r, target, key)) {
            Some(i) => routes[i] = route,
            None if routes.len() >= MOST => {
                return Err(format!(
                    "the macros move {MOST} parameters of effects at most"
                ))
            }
            None => routes.push(route),
        }
        Ok(edits)
    }

    /// Takes a parameter off its macro (off macro `index` only, if there is one). Returns what a
    /// running synth is told, `None` if there was no route.
    pub fn remove_macro_effect(
        &mut self,
        index: Option<usize>,
        target: &str,
        key: &str,
    ) -> Option<ParamEdit> {
        let ours = |r: &Value| {
            let same = index.is_none_or(|index| r["macroIndex"].as_u64() == Some(index as u64));
            same && is_of(r, target, key)
        };
        if !self.drop_macro_effects(ours) {
            return None;
        }
        let (param, _) = self.effect_param(target, key).ok()?;
        Some(ParamEdit::no_macro_route(node_key(target)?, param))
    }

    /// Takes the routes out that `drop` names; false if there were none. The key goes with the
    /// last one.
    pub(super) fn drop_macro_effects(&mut self, drop: impl Fn(&Value) -> bool) -> bool {
        let macros = self.synth_mut().get_mut("macros");
        let Some(macros) = macros.and_then(Value::as_object_mut) else {
            return false;
        };
        let Some(routes) = macros.get_mut(KEY).and_then(Value::as_array_mut) else {
            return false;
        };
        let before = routes.len();
        routes.retain(|r| !drop(r));
        let dropped = routes.len() != before;
        if dropped && routes.is_empty() {
            macros.remove(KEY);
        }
        dropped
    }

    /// `macro_effect` and `remove_macro_effect` of [`apply`](Self::apply).
    pub(super) fn apply_macro_effect(&mut self, name: &str, op: &Value) -> Res<Value> {
        let (target, key) = (str_field(op, "target")?, str_field(op, "key")?);
        if name == "remove_macro_effect" {
            let index = op.get("macro").map(|_| usize_field(op, "macro"));
            let edit = self.remove_macro_effect(index.transpose()?, target, key);
            let edits: Vec<Value> = edit.iter().map(edit_json).collect();
            return Ok(json!({ "removed": edit.is_some(), "edits": edits }));
        }
        let index = usize_field(op, "macro")?;
        let end = |name: &str| {
            number_field(op, name)?.ok_or_else(|| format!("macro_effect needs a '{name}'"))
        };
        let edits = self.set_macro_effect(index, target, key, end("from")?, end("to")?)?;
        Ok(json!({ "edits": edits.iter().map(edit_json).collect::<Vec<_>>() }))
    }
}

fn is_of(route: &Value, target: &str, key: &str) -> bool {
    route["targetId"].as_str() == Some(target) && route["param"].as_str() == Some(key)
}
