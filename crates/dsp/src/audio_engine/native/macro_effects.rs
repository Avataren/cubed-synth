//! Macros that move parameters of the effects.
//!
//! A macro goes to a voice's nodes through the voice's graph, sample by sample. The effects
//! stand behind the sum of the voices and have no inputs for it: there a route says between which
//! two values a parameter goes as the macro goes from 0 to 1, and once a block the parameter is
//! put where its macro is, in the way a song's lane moves it
//! ([`automate_param`](AudioEngine::automate_param)), no farther in a block than a lane may.
//!
//! - A parameter with a route belongs to its macro. What the patch or a hand has it at is kept,
//!   and counts again once the route is gone.
//! - A song's lane on the parameter itself goes before the macro for as long as it plays
//!   ([`hold_from_macro`](AudioEngine::hold_from_macro)).
//! - The macros are those of the whole instrument: the patch's, or what the host says
//!   ([`tell_macros`](AudioEngine::tell_macros)). They stay where they were when the last voice
//!   has ended, as the tails ring on.
//! - Out of silence a parameter is at its place at once, so that a song sounds the same every
//!   time it starts.
//!
//! A route comes with the patch, or as three small edits ([`crate::live`]) while it plays: its
//! two ends and its macro.

use super::*;
use crate::audio_engine::patch::macro_effects_of;
use crate::catalog::{automation_speed, macro_moves, node_spec, ParamSpec};
use crate::live::{self, ParamEdit};

use super::live::EditError;

/// The most parameters the macros of a patch move. (A chain has eight effects as a rule.)
pub const MAX_MACRO_EFFECTS: usize = 32;
/// An output below this (-120 dBFS) is silence.
const SILENT: f32 = 1e-6;

/// One parameter and the macro it belongs to. Places are along the parameter's curve, 0 to 1.
struct Route {
    node: u128,
    param: u16,
    spec: &'static ParamSpec,
    /// How far it may go in a block.
    speed: f32,
    /// `None`: the route is gone and the parameter on its way back to `base`.
    index: Option<usize>,
    /// Where it is with the macro at 0 and at 1.
    ends: [f32; 2],
    /// What the patch has it at.
    base: f32,
    now: f32,
    /// The value the effect was given last.
    told: Option<f32>,
    /// A lane has it.
    held: bool,
}

/// The routes of an engine.
#[derive(Default)]
pub(super) struct MacroEffects {
    list: Vec<Route>,
    /// The macros as the host says them; the patch's own if it says nothing.
    macros: Option<[f32; MACRO_COUNT]>,
    /// The last block had sound in it.
    sounded: bool,
}

impl MacroEffects {
    fn at(&self, node: u128, param: u16) -> Option<usize> {
        let ours = |r: &Route| (r.node, r.param) == (node, param);
        self.list.iter().position(ours)
    }
}

impl AudioEngine {
    /// The routes of a patch, once its effects stand and the live state is there.
    pub(super) fn build_macro_effects(&mut self, routes: &serde_json::Value) {
        self.macro_effects = MacroEffects {
            // (Room for those that come while it plays.)
            list: Vec::with_capacity(MAX_MACRO_EFFECTS),
            ..MacroEffects::default()
        };
        for route in macro_effects_of(routes) {
            let Some(node) = live::node_key(&route.target_id) else {
                continue;
            };
            let Some(param) = self.effect_param(node, &route.param) else {
                continue;
            };
            for edit in ParamEdit::macro_route(node, param, route.macro_index, route.ends) {
                let _ = self.edit_macro_effect(edit);
            }
        }
        // Nothing has sounded: they begin at their places.
        self.macro_effects.sounded = false;
        self.follow_macros();
    }

    /// The number of an effect's parameter.
    fn effect_param(&mut self, node: u128, key: &str) -> Option<u16> {
        let index = self.effect_index(usize::try_from(node).ok()?)?;
        let spec = node_spec(self.effect_stack.effects[index].node.node_type())?;
        Some(spec.param_index(key)? as u16)
    }

    /// Whether a macro moves a parameter of an effect. A host that has values of its own for the
    /// macros says them then before each block ([`tell_macros`](Self::tell_macros)).
    pub fn has_macro_effects(&self) -> bool {
        !self.macro_effects.list.is_empty()
    }

    /// Where the macros of the whole instrument are at the end of the block that comes next, for
    /// the effects: a lane or a controller has them somewhere else than the patch. It holds until
    /// it is said again.
    pub fn tell_macros(&mut self, values: [f32; MACRO_COUNT]) {
        self.macro_effects.macros = Some(values);
    }

    /// A lane takes a parameter from the macro it belongs to, or gives it back. False if no macro
    /// moves it.
    pub fn hold_from_macro(&mut self, node: u128, param: u16, held: bool) -> bool {
        let Some(i) = self.macro_effects.at(node, param) else {
            return false;
        };
        let route = &mut self.macro_effects.list[i];
        if std::mem::replace(&mut route.held, held) && !held {
            // It goes on from where the lane left it.
            let now = self.param_value(node, param);
            let route = &mut self.macro_effects.list[i];
            route.now = route.spec.position(now.unwrap_or(route.base));
            route.told = now;
        }
        true
    }

    /// An edit of a routed parameter by hand is what it goes back to. False if no macro has it.
    pub(super) fn keep_for_later(&mut self, edit: &ParamEdit) -> bool {
        let Some(i) = self.macro_effects.at(edit.node, edit.param) else {
            return false;
        };
        let route = &mut self.macro_effects.list[i];
        route.base = route.spec.sanitize(edit.value);
        true
    }

    /// Takes one of the three edits of a route: an end of it or its macro.
    pub(super) fn edit_macro_effect(&mut self, edit: ParamEdit) -> Result<(), EditError> {
        let param = edit.param & live::ROUTE_PARAM;
        let i = match self.macro_effects.at(edit.node, param) {
            Some(i) => i,
            None => self.add_route(edit.node, param)?,
        };
        let route = &mut self.macro_effects.list[i];
        match edit.param & !live::ROUTE_PARAM {
            live::ROUTE_FROM => route.ends[0] = route.spec.position(edit.value),
            live::ROUTE_TO => route.ends[1] = route.spec.position(edit.value),
            _ => {
                route.index = (0..MACRO_COUNT).find(|index| *index as f32 == edit.value);
            }
        }
        Ok(())
    }

    /// Room for a route to a parameter, which stays where it is until the route has a macro.
    fn add_route(&mut self, node: u128, param: u16) -> Result<usize, EditError> {
        let index = usize::try_from(node)
            .ok()
            .and_then(|id| self.effect_index(id))
            .ok_or(EditError::UnknownNode)?;
        let kind = self.effect_stack.effects[index].node.node_type();
        let spec = node_spec(kind)
            .and_then(|spec| spec.params.get(param as usize))
            .filter(|spec| macro_moves(kind, spec))
            .ok_or(EditError::UnknownParam)?;
        let speed = automation_speed(kind, spec);
        let base = self
            .param_value(node, param)
            .ok_or(EditError::UnknownParam)?;
        if self.macro_effects.list.len() >= MAX_MACRO_EFFECTS {
            return Err(EditError::QueueFull);
        }
        // (Without routes nobody listened: it may be in the middle of a sound.)
        self.macro_effects.sounded |= self.macro_effects.list.is_empty();
        let now = spec.position(base);
        self.macro_effects.list.push(Route {
            node,
            param,
            spec,
            speed,
            index: None,
            ends: [now; 2],
            base,
            now,
            told: Some(base),
            held: false,
        });
        Ok(self.macro_effects.list.len() - 1)
    }

    /// Before a block: puts every routed parameter where its macro has it, or as near to it as a
    /// block may take it.
    pub(super) fn follow_macros(&mut self) {
        let macros = self.macro_effects.macros.unwrap_or(self.macro_values);
        let at_once = !self.macro_effects.sounded;
        let mut i = 0;
        while i < self.macro_effects.list.len() {
            let route = &mut self.macro_effects.list[i];
            if route.held {
                i += 1;
                continue;
            }
            let to = match route.index {
                Some(index) => {
                    let [from, to] = route.ends;
                    from + (to - from) * macros[index]
                }
                None => route.spec.position(route.base),
            };
            route.now = if at_once {
                to
            } else {
                route.now + (to - route.now).clamp(-route.speed, route.speed)
            };
            let home = route.index.is_none() && route.now == to;
            let value = if home {
                route.base
            } else {
                route.spec.value_at(route.now)
            };
            if route.told != Some(value) {
                route.told = Some(value);
                let (node, param) = (route.node, route.param);
                let _ = self.automate_param(node, param, value);
            }
            if home {
                self.macro_effects.list.swap_remove(i);
            } else {
                i += 1;
            }
        }
    }

    /// After a block of an engine with routes: whether it had sound in it.
    pub(super) fn listen_for_silence(&mut self) {
        let loud = |side: &[f32]| side.iter().any(|x| x.abs() > SILENT);
        self.macro_effects.sounded = loud(&self.effect_left) || loud(&self.effect_right);
    }
}
