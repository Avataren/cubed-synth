//! A patch in a few lines: nodes with their settings as JSON (an option by its
//! name), wires, macros, and the shortest document that says the same.

use cubed_dsp::catalog::{self, ModulationType, ParamKind, StateShape};
use cubed_dsp::patch_edit::PatchDoc;
use cubed_dsp::{modules, PortId};
use serde_json::{json, Value};

/// How a wire acts on the input it goes to.
#[derive(Clone, Copy)]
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

/// What becomes of a signal on its way, as the patch format numbers it.
pub mod bend {
    pub const NONE: i32 = 0;
    /// One less the signal.
    pub const INVERT: i32 = 1;
    pub const SQUARE: i32 = 2;
}

/// The inputs and outputs the sounds use, by what they are called here.
pub mod port {
    use cubed_dsp::PortId;

    pub const OUT: PortId = PortId::AudioOutput0;
    pub const OUT2: PortId = PortId::AudioOutput1;
    pub const OUT4: PortId = PortId::AudioOutput3;
    pub const IN: PortId = PortId::AudioInput0;
    pub const IN2: PortId = PortId::AudioInput1;
    pub const M1: PortId = PortId::ParamMod1;
    pub const M2: PortId = PortId::ParamMod2;
    pub const M3: PortId = PortId::ParamMod3;
    pub const M4: PortId = PortId::ParamMod4;
    pub const GAIN: PortId = PortId::GainMod;
    pub const DETUNE: PortId = PortId::DetuneMod;
    pub const CUTOFF: PortId = PortId::CutoffMod;
    /// A throat's.
    pub const SIZE: PortId = PortId::CutoffMod;
    pub const MOUTH: PortId = PortId::ParamMod1;
    pub const TONGUE: PortId = PortId::ParamMod2;
    pub const RASP: PortId = PortId::ParamMod3;
    pub const PUSH: PortId = PortId::ParamMod4;
    pub const BREATH: PortId = PortId::ResonanceMod;
    pub const FALSETTO: PortId = PortId::EnvelopeMod;
    pub const MOOD: PortId = PortId::ModIndex;
}

/// A node of a patch: its id.
#[derive(Clone)]
pub struct Node(String);

pub struct Patch {
    doc: PatchDoc,
    /// The effects, in the order they were added.
    effects: Vec<String>,
    level: f32,
}

#[allow(dead_code)]
impl Patch {
    /// A voice that is silent so far: the nodes every patch has, and the mixer that
    /// all that is heard goes to.
    pub fn new(title: &str) -> Patch {
        let mut doc = PatchDoc::new(title);
        for node in doc.nodes() {
            let effect = catalog::effect_spec(&node.type_name).is_some();
            if effect || matches!(node.type_name.as_str(), "oscillator" | "envelope") {
                doc.remove_node(&node.id).expect("a node that may go");
            }
        }
        doc.set_voice_count(4).expect("a count of voices");
        Patch {
            doc,
            effects: Vec::new(),
            level: 1.0,
        }
    }

    /// How many notes sound at once (4 if this is not called).
    pub fn voices(&mut self, count: usize) {
        self.doc.set_voice_count(count).expect("a count of voices");
    }

    /// Adds a node, or an effect after the others. A generator's gain starts at 1:
    /// levels are set where it is mixed.
    pub fn add(&mut self, kind: &str, name: &str, settings: Value) -> Node {
        let id = self.doc.add_node(kind).expect(kind);
        let spec = catalog::node_spec(kind).expect(kind);
        if spec.param("tempo_sync").is_some() {
            // (A new node follows the song's tempo, which a game has none of.)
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
        if modules::spec_of(kind).is_some() && spec.param("gain").is_some() {
            self.set(&node, json!({"gain": 1}));
        }
        self.set(&node, settings);
        node
    }

    pub fn set(&mut self, node: &Node, settings: Value) {
        let title = self.doc.name();
        let kind = self.doc.node_type(&node.0).expect("a node of this patch");
        let spec = catalog::node_spec(&kind).expect("a known type");
        for (key, value) in settings.as_object().expect("settings are an object") {
            let what = format!("{title}: {kind}.{key} = {value}");
            let param = spec.param(key).unwrap_or_else(|| panic!("{what}: unknown"));
            let value = match value.as_str() {
                Some(option) => {
                    let at = param.options.iter().position(|o| *o == option);
                    json!(at.unwrap_or_else(|| panic!("{what}: not in {:?}", param.options)))
                }
                None => value.clone(),
            };
            let number = matches!(param.kind, ParamKind::Float | ParamKind::Int);
            if let Some(x) = value.as_f64().filter(|_| number) {
                let range = param.min..=param.max;
                assert!(range.contains(&x), "{what}: not in {range:?}");
            }
            self.doc.set_param(&node.0, key, &value).expect(&what);
        }
    }

    fn own(&self, kind: &str) -> Node {
        let node = self.doc.nodes().into_iter().find(|n| n.type_name == kind);
        Node(node.expect("every patch has it").id)
    }

    /// How hard the note was struck, 0 to 1.
    pub fn velocity(&self) -> Node {
        self.own("global_velocity")
    }

    /// The note's pitch: `DETUNE` moves all of the voice, in semitones.
    pub fn pitch(&self) -> Node {
        self.own("global_frequency")
    }

    /// The voice's mixer.
    pub fn mixer(&self) -> Node {
        self.own("mixer")
    }

    pub fn connect(
        &mut self,
        (from, output): (&Node, PortId),
        (to, input): (&Node, PortId),
        by: By,
        amount: f32,
        bend: i32,
    ) {
        let title = self.doc.name();
        self.doc
            .connect(&from.0, output, &to.0, input, amount, by.value(), bend)
            .unwrap_or_else(|e| panic!("{title}: {output:?} to {input:?}: {e}"));
    }

    /// All that goes to the voice's output, louder or quieter than it says: for a
    /// sound whose balance is right and whose luckiest hit is too high.
    pub fn level(&mut self, level: f32) {
        self.level = level;
    }

    /// A node's first output to an input.
    pub fn wire(&mut self, from: &Node, to: &Node, input: PortId, by: By, amount: f32) {
        self.connect((from, port::OUT), (to, input), by, amount, bend::NONE);
    }

    /// Both sides of a sound into a node that takes two.
    pub fn pair(&mut self, from: &Node, to: &Node, amount: f32) {
        self.wire(from, to, port::IN, By::Add, amount);
        let right = (from, port::OUT2);
        self.connect(right, (to, port::IN2), By::Add, amount, bend::NONE);
    }

    /// A sound of one side into both of a node that takes two.
    pub fn pair_mono(&mut self, from: &Node, to: &Node, amount: f32) {
        for side in [port::IN, port::IN2] {
            self.wire(from, to, side, By::Add, amount);
        }
    }

    /// Both sides of a sound to the voice's output.
    pub fn out(&mut self, from: &Node, amount: f32) {
        let mixer = self.mixer();
        self.pair(from, &mixer, amount);
    }

    /// A sound of one side to the voice's output.
    pub fn out_mono(&mut self, from: &Node, amount: f32) {
        let mixer = self.mixer();
        self.pair_mono(from, &mixer, amount);
    }

    /// An envelope on the level of the whole voice.
    pub fn amp(&mut self, settings: Value) -> Node {
        let env = self.add("envelope", "Level", settings);
        let mixer = self.mixer();
        self.wire(&env, &mixer, port::GAIN, By::Times, 1.0);
        env
    }

    /// Macro `index` (0 to 3) to an input.
    pub fn turn(&mut self, index: usize, to: &Node, input: PortId, by: By, amount: f32) {
        self.turn_bent(index, to, input, by, amount, bend::NONE);
    }

    pub fn turn_bent(
        &mut self,
        index: usize,
        to: &Node,
        input: PortId,
        by: By,
        amount: f32,
        bend: i32,
    ) {
        // The format takes a route of nothing, or less, as none.
        assert!(amount > 0.0, "{}: macro {index}", self.doc.name());
        self.doc
            .set_macro_route(index, &to.0, input, amount, by.value(), bend)
            .unwrap_or_else(|e| panic!("{}: macro {index} to {input:?}: {e}", self.doc.name()));
    }

    /// Where a macro is until the game moves it (0 if this is not called).
    pub fn start(&mut self, index: usize, value: f64) {
        self.doc.set_macro_value(index, value).expect("a macro");
    }

    /// The document as it is stored: only the effects that were added, no setting
    /// that says what its absence says too, and the same ids every time.
    pub fn into_json(mut self, name: &str) -> String {
        let mixer = self.mixer();
        for wire in self.doc.connections() {
            let sound = [port::IN, port::IN2].contains(&wire.to_port);
            if self.level != 1.0 && sound && wire.to_id == mixer.0 {
                let from = wire.from_port.unwrap_or(port::OUT);
                self.doc
                    .set_amount(
                        &wire.from_id,
                        from,
                        &wire.to_id,
                        wire.to_port,
                        wire.amount * self.level,
                    )
                    .expect("a wire of this patch");
            }
        }
        let faults = self.doc.validate();
        assert!(faults.is_empty(), "{name}: {faults:?}");
        let nodes = self.doc.nodes();
        let title = self.doc.name();
        let mut root = self.doc.into_value();
        root["metadata"] = json!({"id": format!("game_{name}"), "name": title, "version": 1});
        let synth = root["synthState"].as_object_mut().expect("a patch");
        synth.insert("effectChain".into(), json!(self.effects));
        for spec in catalog::all_specs() {
            let Some(states) = spec.state_map.and_then(|map| synth.get_mut(map)) else {
                continue;
            };
            if spec.state_shape != StateShape::Map {
                continue;
            }
            let states = states.as_object_mut().expect("states by id");
            // The states the nodes that were taken out left behind.
            states.retain(|id, _| nodes.iter().any(|n| n.id == *id));
            for node in nodes.iter().filter(|n| n.type_name == spec.type_name) {
                let Some(state) = states.get_mut(&node.id).and_then(Value::as_object_mut) else {
                    continue;
                };
                state.retain(|key, value| !is_absence(spec.type_name, key, value));
            }
        }
        synth.retain(|key, value| {
            let map = catalog::all_specs().any(|s| s.state_map == Some(key.as_str()));
            !map || value.as_object().is_none_or(|states| !states.is_empty())
        });
        if let Some(macros) = synth.get("macros") {
            if macros["routes"].as_array().is_none_or(Vec::is_empty) {
                synth.remove("macros");
            }
        }
        for key in ["glides", "audioAssets"] {
            let of = if key == "glides" {
                &mut root["synthState"]
            } else {
                &mut root
            };
            let unused = of[key]
                .as_object()
                .is_none_or(|states| states.values().all(|state| state["active"] == json!(false)));
            if unused {
                of.as_object_mut().expect("a patch").remove(key);
            }
        }
        let kinds = root["synthState"]["layout"]["canonicalVoice"]["nodes"].as_object_mut();
        let kinds = kinds.expect("nodes by type");
        kinds.retain(|_, nodes| nodes.as_array().is_some_and(|nodes| !nodes.is_empty()));
        shorten(&mut root);
        let mut text = root.to_string();
        // In the order they were added.
        let voice = nodes.iter().filter(|n| n.id.len() == 36);
        for (i, node) in voice.enumerate() {
            let id = format!("00000000-0000-4000-8000-{:012x}", i + 1);
            text = text.replace(&node.id, &id);
        }
        // States are in the order of their ids: the new ones.
        let root: Value = serde_json::from_str(&text).expect("what was just written");
        format!("{root}\n")
    }
}

/// Whether a stored setting is what the loader takes for one that is not there. The
/// modules' are the catalogue's defaults; the older nodes' are the few that came
/// after the format.
fn is_absence(kind: &str, key: &str, value: &Value) -> bool {
    if let Some(spec) = modules::spec_of(kind) {
        return spec.param(key).is_some_and(|p| *value == p.default_value());
    }
    if ["tempo_sync", "division"].contains(&key) {
        let spec = catalog::node_spec(kind);
        let param = spec.and_then(|spec| spec.param(key));
        return param.is_some_and(|p| *value == p.default_value());
    }
    let late = match kind {
        "envelope" => ["delay", "hold", "shape", "retrigger"].contains(&key),
        "lfo" => ["delay", "fade", "phaseSpread"].contains(&key),
        "filter" => ["drive", "response"].contains(&key),
        _ => false,
    };
    late && value.as_f64() == Some(0.0)
}

/// Numbers as short as the 32 bits that the engine keeps of them.
fn shorten(value: &mut Value) {
    match value {
        Value::Array(values) => values.iter_mut().for_each(shorten),
        Value::Object(values) => values.values_mut().for_each(shorten),
        Value::Number(number) if number.is_f64() => {
            let x = number.as_f64().unwrap_or(0.0) as f32;
            *value = json!(x.to_string().parse::<f64>().expect("a number"));
        }
        _ => {}
    }
}
