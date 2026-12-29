//! A synth patch in a few lines: nodes by name, their settings as JSON (an option by
//! its name), and wires.

use std::collections::BTreeMap;

use cubed_dsp::catalog::{self, ModulationType, ParamKind, StateShape};
use cubed_dsp::modules;
use cubed_dsp::patch_edit::{NodeInfo, PatchDoc};
use cubed_dsp::PortId;
use serde_json::{json, Value};

/// How a wire acts on the input it goes to.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum By {
    /// The source times the amount is added.
    Add,
    /// The input is multiplied by the source times the amount.
    Times,
    /// The input is multiplied by one plus the source times the amount.
    Swing,
}

impl By {
    fn value(self) -> i32 {
        match self {
            By::Add => ModulationType::Additive.value(),
            By::Times => ModulationType::Vca.value(),
            By::Swing => ModulationType::Bipolar.value(),
        }
    }
}

/// What the synth around the patch puts on its macros.
#[allow(dead_code)]
pub mod knob {
    /// The modulation wheel and the aftertouch: 0 at rest.
    pub const WHEEL: usize = 0;
    /// Brightness (controller 74): 0.5 at rest.
    pub const BRIGHTNESS: usize = 1;
    /// Resonance (controller 71): 0.5 at rest.
    pub const RESONANCE: usize = 2;
    /// Breath (controller 2): 0 at rest.
    pub const BREATH: usize = 3;
}

/// A node of a patch: its id.
#[derive(Clone, Debug, PartialEq)]
pub struct Node(String);

pub struct Patch {
    name: String,
    doc: PatchDoc,
    effects: Vec<String>,
}

const OUT: PortId = PortId::AudioOutput0;

#[allow(dead_code)]
impl Patch {
    /// A voice that is silent so far: pitch, gate, velocity, glide and the mixer
    /// that everything heard goes to.
    pub fn new(name: &str) -> Patch {
        let mut doc = PatchDoc::new(name);
        let unwanted = |n: &NodeInfo| {
            let effect = catalog::effect_spec(&n.type_name).is_some();
            effect || ["oscillator", "envelope"].contains(&n.type_name.as_str())
        };
        for node in doc.nodes().into_iter().filter(unwanted) {
            doc.remove_node(&node.id).expect("a node that may go");
        }
        Patch {
            name: name.to_string(),
            doc,
            effects: Vec::new(),
        }
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    /// Adds a node (or an effect, after the others). Its pitch, gate and velocity
    /// are wired by themselves. `name` is what a bank's `set` calls it.
    pub fn add(&mut self, kind: &str, name: &str, settings: Value) -> Node {
        let id = self
            .doc
            .add_node(kind)
            .unwrap_or_else(|e| panic!("{}: {name}: {e}", self.name));
        let spec = catalog::node_spec(kind).expect("a type of the catalogue");
        if spec.param("tempo_sync").is_some() {
            // (New nodes follow the song's tempo; a sound of the bank does if it says so.)
            self.doc
                .set_param(&id, "tempo_sync", &json!(0))
                .expect("it can be off");
        }
        if spec.is_effect() {
            self.effects.push(id.clone());
        } else {
            self.doc.rename_node(&id, name).expect("a node just added");
        }
        let node = Node(id);
        self.set(&node, settings);
        node
    }

    /// Changes settings: numbers, booleans, options by name or index.
    pub fn set(&mut self, node: &Node, settings: Value) {
        let kind = self.doc.node_type(&node.0).expect("a node of this patch");
        let spec = catalog::node_spec(&kind).expect("a type of the catalogue");
        for (key, value) in settings.as_object().expect("settings are an object") {
            let what = || format!("{}: {kind}.{key}", self.name);
            let param = spec
                .param(key)
                .unwrap_or_else(|| panic!("{}: there is no such setting", what()));
            let value = match (value.as_str(), param.kind) {
                (Some(option), ParamKind::Enum) => {
                    let index = param.options.iter().position(|o| *o == option);
                    let index = index.unwrap_or_else(|| {
                        panic!("{} is one of {:?}, not {option}", what(), param.options)
                    });
                    json!(index)
                }
                _ => value.clone(),
            };
            if let Some(x) = value.as_f64().filter(|_| param.kind != ParamKind::Enum) {
                let bool = param.kind == ParamKind::Bool;
                assert!(
                    bool || (param.min..=param.max).contains(&x),
                    "{} goes from {} to {}, not to {x}",
                    what(),
                    param.min,
                    param.max
                );
            }
            let set = self.doc.set_param(&node.0, key, &value);
            set.unwrap_or_else(|e| panic!("{}: {e}", what()));
        }
    }

    /// The node every patch has one of.
    fn own(&self, kind: &str) -> Node {
        let node = self.doc.nodes().into_iter().find(|n| n.type_name == kind);
        Node(node.expect("every patch has it").id)
    }

    /// The note's velocity, 0 to 1 (as its settings bend it).
    pub fn velocity(&self) -> Node {
        self.own("global_velocity")
    }

    /// The note's pitch: `DetuneMod` moves all of the voice, in semitones.
    pub fn pitch(&self) -> Node {
        self.own("global_frequency")
    }

    /// The voice's mixer: `GainMod`, `StereoPan`.
    pub fn mixer(&self) -> Node {
        self.own("mixer")
    }

    /// Any output to any input. `transform`: 0 as it is, 1 one less it, 2 squared,
    /// 3 cubed.
    pub fn connect(
        &mut self,
        from: (&Node, PortId),
        to: (&Node, PortId),
        by: By,
        amount: f32,
        transform: i32,
    ) {
        let (from_id, to_id) = (&from.0 .0, &to.0 .0);
        self.doc
            .connect(from_id, from.1, to_id, to.1, amount, by.value(), transform)
            .unwrap_or_else(|e| panic!("{}: {:?} to {:?}: {e}", self.name, from.1, to.1));
    }

    /// How many notes the patch plays at once where it is played by itself. (A bank says it for its
    /// programs.)
    pub fn voices(&mut self, count: usize) {
        let set = self.doc.set_voice_count(count);
        set.expect("a count of voices");
    }

    /// A node's (first) output to an input.
    pub fn wire(&mut self, from: &Node, to: &Node, port: PortId, by: By, amount: f32) {
        self.connect((from, OUT), (to, port), by, amount, 0);
    }

    /// Both sides of a sound into a node that takes two.
    pub fn pair(&mut self, from: &Node, to: &Node, amount: f32) {
        let right = (from, PortId::AudioOutput1);
        self.wire(from, to, PortId::AudioInput0, By::Add, amount);
        self.connect(right, (to, PortId::AudioInput1), By::Add, amount, 0);
    }

    /// The first side alone into a node.
    pub fn mono(&mut self, from: &Node, to: &Node, amount: f32) {
        self.wire(from, to, PortId::AudioInput0, By::Add, amount);
    }

    /// Both sides of a sound to the voice's output.
    pub fn out(&mut self, from: &Node, amount: f32) {
        let mixer = self.mixer();
        self.pair(from, &mixer, amount);
    }

    /// A sound of one side to the voice's output.
    pub fn out_mono(&mut self, from: &Node, amount: f32) {
        let mixer = self.mixer();
        for side in [PortId::AudioInput0, PortId::AudioInput1] {
            self.wire(from, &mixer, side, By::Add, amount);
        }
    }

    /// An envelope on the level of the whole voice.
    pub fn amp(&mut self, name: &str, settings: Value) -> Node {
        let env = self.add("envelope", name, settings);
        let mixer = self.mixer();
        self.wire(&env, &mixer, PortId::GainMod, By::Times, 1.0);
        env
    }

    /// One of the synth's macros (see [`knob`]) to an input.
    pub fn knob(&mut self, index: usize, to: &Node, port: PortId, by: By, amount: f32) {
        self.route(index, to, port, by, amount, 0);
    }

    /// [`knob`](Patch::knob) the other way round, for what has to fall as the macro
    /// rises: the input gets the amount times one less the macro.
    pub fn knob_down(&mut self, index: usize, to: &Node, port: PortId, by: By, amount: f32) {
        self.route(index, to, port, by, amount, 1);
    }

    /// [`knob`](Patch::knob) cubed: an eighth of the amount with the macro in the middle, which is
    /// where some of them rest.
    pub fn knob_cubed(&mut self, index: usize, to: &Node, port: PortId, by: By, amount: f32) {
        self.route(index, to, port, by, amount, 3);
    }

    fn route(&mut self, index: usize, to: &Node, port: PortId, by: By, amount: f32, bend: i32) {
        // An amount below 0 is no route to a patch: it would go without a word.
        assert!(amount > 0.0, "{}: macro {index} to {port:?}", self.name);
        let route = self
            .doc
            .set_macro_route(index, &to.0, port, amount, by.value(), bend);
        route.unwrap_or_else(|e| panic!("{}: macro {index} to {port:?}: {e}", self.name));
    }

    /// Where a macro is set in the patch itself.
    pub fn macro_at(&mut self, index: usize, value: f32) {
        let set = self.doc.set_macro_value(index, value as f64);
        set.expect("one of four macros");
    }

    /// A macro moves a parameter of an effect: from `from` with the macro at 0 to `to` with it at 1.
    /// The parameter's own value becomes the one it has with the macro where it is now
    /// ([`macro_at`](Self::macro_at) goes before), for a reader that does not know of such routes.
    pub fn knob_effect(&mut self, index: usize, to: &Node, key: &str, from: f64, end: f64) {
        let what = || format!("{}: macro {index} to {key}", self.name);
        let made = self.doc.set_macro_effect(index, &to.0, key, from, end);
        made.unwrap_or_else(|e| panic!("{}: {e}", what()));
        let kind = self.doc.node_type(&to.0).expect("a node of this patch");
        let spec = catalog::node_spec(&kind).and_then(|spec| spec.param(key));
        let spec = spec.expect("a setting it has");
        let at = self.doc.macro_values()[index];
        let [from, end] = [from, end].map(|x| spec.position(x as f32));
        let value = spec.value_at(from + (end - from) * at);
        self.set(to, json!({ key: value }));
    }

    /// The voices run at twice the rate: half as much of what folds back, for twice the cost.
    pub fn at_twice_the_rate(&mut self) {
        self.doc.set_oversampling(2.0).expect("a rate there is");
    }

    /// The document as a bank keeps it: only the effects that were added, no
    /// setting that says what its absence says too, and the same ids every time.
    pub fn json(self) -> Value {
        let faults = self.doc.validate();
        assert!(faults.is_empty(), "{}: {faults:?}", self.name);
        let nodes = self.doc.nodes().into_iter().chain(self.doc.effects());
        let kinds: BTreeMap<String, String> = nodes.map(|n| (n.id, n.type_name)).collect();
        // In the order they were added, which is the same every time.
        let ids: Vec<String> = self.doc.nodes().into_iter().map(|n| n.id).collect();
        let mut root = self.doc.into_value();
        root["metadata"] =
            json!({"id": format!("gm_{}", self.name), "name": self.name, "version": 1});
        let synth = root["synthState"].as_object_mut().expect("a patch");
        synth.insert("effectChain".into(), json!(self.effects));
        let maps = catalog::all_specs().filter(|s| s.state_shape == StateShape::Map);
        for map in maps.filter_map(|s| s.state_map) {
            if let Some(states) = synth.get_mut(map).and_then(Value::as_object_mut) {
                states.retain(|id, _| kinds.contains_key(id));
                // (These write down all they have; of the song's tempo only what they do with it.)
                for (id, state) in states.iter_mut() {
                    let spec = catalog::node_spec(&kinds[id]).expect("a type of the catalogue");
                    let state = state.as_object_mut().expect("a state");
                    for key in ["tempo_sync", "division"] {
                        let absent = spec.param(key).map(|p| p.default_value());
                        if state.get(key) == absent.as_ref() {
                            state.remove(key);
                        }
                    }
                }
                if states.is_empty() {
                    synth.remove(map);
                }
            }
        }
        if let Some(states) = synth
            .get_mut(modules::STATE_MAP)
            .and_then(Value::as_object_mut)
        {
            for (id, state) in states {
                let Some(spec) = kinds.get(id).and_then(|kind| modules::spec_of(kind)) else {
                    continue;
                };
                let state = state.as_object_mut().expect("a state");
                state.retain(|key, value| {
                    let param = spec.param(key);
                    param.is_none_or(|p| *value != p.default_value())
                });
            }
        }
        let mut text = root.to_string();
        for (i, id) in ids.iter().enumerate() {
            if id.len() == 36 {
                text = text.replace(id, &format!("00000000-0000-4000-8000-{:012x}", i + 1));
            }
        }
        let mut root = serde_json::from_str(&text).expect("still JSON");
        shorten(&mut root);
        root
    }
}

/// Writes a number that came from an `f32` as shortly as an `f32` is written: 0.1, not
/// 0.10000000149011612. A patch reads the same value from it.
fn shorten(value: &mut Value) {
    match value {
        Value::Array(list) => list.iter_mut().for_each(shorten),
        Value::Object(map) => map.values_mut().for_each(shorten),
        Value::Number(number) if number.is_f64() => {
            let long = number.as_f64().expect("a number");
            let short: f64 = (long as f32).to_string().parse().expect("a number");
            if long as f32 as f64 == long {
                *value = json!(short);
            }
        }
        _ => {}
    }
}
