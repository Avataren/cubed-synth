//! The drum kits: nearly all of it is the percussion node, a tone, metal, noise and a
//! click started by one blow, and what a kit says is how much of each and of what colour.
//!
//! `drums_kits.rs` has the kits as text, a line for a drum: its key, what it is made of
//! (a patch, or a drum with a name) and how the bank plays it, then its settings,
//! `Node key=value ..`, options by their names with `_` for a space. Colours are what is
//! heard. Drums that differ in gain and note only share an engine.

use cubed_dsp::catalog::{self, ParamKind};
use cubed_dsp::PortId;
use serde_json::{json, Map, Value};

use super::patch::{knob, By, Node, Patch};
use super::Bank;

#[path = "drums_hand.rs"]
mod drums_hand;
#[path = "drums_kits.rs"]
mod drums_kits;

/// What the brightness knob moves a colour by from end to end, as a part of its range:
/// two octaves of a noise's, one and a half of a metal's.
const BRIGHT: f32 = 0.23;
/// The same for the filter: two octaves.
const OPEN: f32 = 0.2;
/// The filter again, by how hard the drum is struck: open at the hardest, an octave
/// down for a soft stroke.
const HARD: f32 = 0.16;
/// And how much harder the stick gets.
const TOUCH: f32 = 0.3;
/// And a plate's brightness: half as much again as its own setting goes either way.
const SHINE: f32 = 0.5;
/// And how far it tilts what a hand strikes or shakes.
const TILT: f32 = 0.4;
/// How far a hand can move the pitch of a slide, in semitones.
const BEND: f32 = 24.0;

/// One of a patch's layers, its colours open to the brightness knob. How hard it was
/// struck goes to its tone only: the level follows outside.
fn struck(p: &mut Patch, name: &str) -> Node {
    let node = p.add("percussion", name, json!({"velocity": 0.0, "gain": 1.0}));
    p.knob(knob::BRIGHTNESS, &node, PortId::ParamMod2, By::Add, BRIGHT);
    node
}

/// Takes away what is above a drum's own highs: shells and skins have little up there.
/// One side is enough for what stands in one place, and half the work.
fn air(p: &mut Patch, layers: &[Node]) {
    let air = p.add(
        "zdf_filter",
        "Air",
        json!({"model": "Clean 12 dB", "cutoff": 10_240.0}),
    );
    p.knob(knob::BRIGHTNESS, &air, PortId::CutoffMod, By::Add, OPEN);
    let velocity = p.velocity();
    p.wire(&velocity, &air, PortId::CutoffMod, By::Add, HARD);
    for layer in layers {
        p.mono(layer, &air, 1.0);
    }
    p.out_mono(&air, 1.0);
}

/// One blow of everything.
fn one() -> Patch {
    let mut p = Patch::new("drum_one");
    let drum = struck(&mut p, "Drum");
    p.out(&drum, 1.0);
    p
}

/// Two that sound together, each with its own way to answer the velocity: the skin of a
/// tom or a conga and the hand or stick on it, the two groups of partials of a bell.
fn pair() -> Patch {
    let mut p = Patch::new("drum_pair");
    for name in ["Drum", "Top"] {
        let layer = struck(&mut p, name);
        p.out(&layer, 1.0);
    }
    p
}

/// The same under a filter, for the drums that are in every song: the body of a kick and
/// its beater, the shell of a snare and its wires.
fn two() -> Patch {
    let mut p = Patch::new("drum_two");
    let layers = ["Drum", "Top"].map(|name| {
        let layer = struck(&mut p, name);
        p.set(&layer, json!({"width": 0.0}));
        layer
    });
    air(&mut p, &layers);
    p
}

/// A drum with skins: two heads and the air between them, what is too high to be a tone,
/// the wires under a snare, the stick.
pub fn skins(name: &str) -> (Patch, Node) {
    let mut p = Patch::new(name);
    let skins = p.add("drum", "Skins", json!({"velocity": 0.0, "gain": 1.0}));
    p.knob(knob::BRIGHTNESS, &skins, PortId::ParamMod2, By::Add, BRIGHT);
    p.knob(knob::BRIGHTNESS, &skins, PortId::ParamMod4, By::Add, TOUCH);
    p.out(&skins, 1.0);
    (p, skins)
}

/// What a program that plays [`skins`] sets, as text like that of the kits.
pub fn skin(text: &str) -> Value {
    let words = text.split_whitespace();
    let pairs = words.map(|word| word.split_once('=').expect("key=value"));
    pairs
        .map(|(key, value)| json!(["Skins", key, setting("Skins", key, value)]))
        .collect()
}

/// One whose pitch a hand or a breath moves: scratches, whistles.
fn slide() -> Patch {
    let mut p = Patch::new("drum_slide");
    let drum = struck(&mut p, "Drum");
    p.out(&drum, 1.0);
    let bend = p.add("stages", "Bend", json!({"sustain": 0}));
    p.wire(&bend, &drum, PortId::DetuneMod, By::Add, BEND);
    p
}

/// A cymbal, by itself: the plates have a node of their own.
fn metal() -> Patch {
    let mut p = Patch::new("drum_metal");
    let plate = p.add("metal", "Plate", json!({"velocity": 0.0, "gain": 1.0}));
    p.knob(knob::BRIGHTNESS, &plate, PortId::ParamMod2, By::Add, SHINE);
    p.out(&plate, 1.0);
    p
}

/// A skin under a hand (or a light stick).
fn hand() -> Patch {
    let mut p = Patch::new("drum_hand");
    let skin = p.add("hand_drum", "Skin", json!({"velocity": 0.0, "gain": 1.0}));
    p.knob(knob::BRIGHTNESS, &skin, PortId::ParamMod2, By::Add, TILT);
    p.out(&skin, 1.0);
    p
}

/// A piece of wood: claves, blocks, the stick across the rim. It rings at its `note`.
fn wood() -> Patch {
    let mut p = Patch::new("drum_wood");
    let wood = p.add(
        "modal",
        "Wood",
        json!({"model": "Wood block", "vel_level": 0.0}),
    );
    p.knob(knob::BRIGHTNESS, &wood, PortId::ParamMod4, By::Add, TILT);
    p.out(&wood, 1.0);
    p
}

/// Beads in a gourd, a stick on a comb, hands that clap.
fn shaken() -> Patch {
    let mut p = Patch::new("drum_shaken");
    let beads = p.add("shaker", "Beads", json!({"velocity": 0.0, "gain": 1.0}));
    p.knob(knob::BRIGHTNESS, &beads, PortId::ParamMod2, By::Add, TILT);
    p.out(&beads, 1.0);
    p
}

/// A drum as the text of its kit has it.
#[derive(Clone)]
struct Drum {
    /// Its key, or the name others know it by.
    name: String,
    patch: String,
    /// Level, place and sends, as the bank spells them.
    mix: Map<String, Value>,
    /// Node, key and value.
    set: Vec<(String, String, Value)>,
}

impl Drum {
    /// `key what gain=.. pan=..`; `what` is a patch, or one of the drums `before` it.
    fn read(line: &str, before: &[Drum]) -> Drum {
        let mut words = line.split_whitespace();
        let mut next = || words.next().expect("a key and what it plays").to_string();
        let (name, what) = (next(), next());
        let mut drum = match before.iter().find(|drum| drum.name == what) {
            Some(like) => like.clone(),
            None => Drum {
                name: String::new(),
                patch: format!("drum_{what}"),
                mix: Map::new(),
                set: Vec::new(),
            },
        };
        drum.name = name;
        for word in words {
            let (key, value) = word.split_once('=').expect("key=value");
            let value = match key {
                "name" => json!(value.replace('_', " ")),
                _ => serde_json::from_str(value).expect("a number or a bool"),
            };
            drum.mix.insert(key.to_string(), value);
        }
        drum
    }

    /// The last word on a setting counts.
    fn put(&mut self, node: &str, key: &str, value: &str) {
        let value = setting(node, key, value);
        match self.set.iter_mut().find(|(n, k, _)| n == node && k == key) {
            Some(there) => there.2 = value,
            None => self.set.push((node.into(), key.into(), value)),
        }
    }

    /// Its entry in the bank, if a key plays it.
    fn entry(&self) -> Option<Value> {
        let key: u8 = self.name.parse().ok()?;
        let mut entry = json!({"key": key, "patch": self.patch, "set": self.set});
        for (key, value) in &self.mix {
            entry[key] = value.clone();
        }
        Some(entry)
    }
}

/// A setting as the bank stores it: what the brightness knob adds at rest, and the
/// hardest stroke, is taken off.
fn setting(node: &str, key: &str, text: &str) -> Value {
    let kind = match node {
        "Drum" | "Top" => "percussion",
        "Plate" => "metal",
        "Air" => "zdf_filter",
        "Bend" => "stages",
        "Skins" => "drum",
        "Wood" => "modal",
        "Skin" => "hand_drum",
        "Beads" => "shaker",
        _ => panic!("no drum has a node {node}"),
    };
    let spec = catalog::node_spec(kind).expect("a type of the catalogue");
    let param = spec
        .param(key)
        .unwrap_or_else(|| panic!("{kind} has no {key}"));
    if param.kind == ParamKind::Enum {
        let name = text.replace('_', " ");
        let option = param.options.iter().position(|o| *o == name);
        return json!(option.unwrap_or_else(|| panic!("{node} {key} cannot be {name}")));
    }
    let value: f64 = text.parse().expect("a number");
    let octaves = (param.max / param.min).log2();
    let half = |amount: f32| (0.5 * amount as f64 * octaves).exp2();
    let rest = match key {
        "brightness" if node == "Plate" => value - 0.5 * SHINE as f64,
        "brightness" => value - 0.5 * TILT as f64,
        "hardness" if node == "Skin" => value - 0.5 * TILT as f64,
        "noise_color" | "metal_color" => value / half(BRIGHT),
        "slap_color" | "click_color" | "wires_color" if kind == "drum" => value / half(BRIGHT),
        "hardness" if kind == "drum" => value - 0.5 * TOUCH as f64,
        "cutoff" => value / half(OPEN + 2.0 * HARD),
        _ => value,
    };
    if rest.fract() == 0.0 {
        json!(rest as i64)
    } else {
        json!(((rest * 1e4).round() / 1e4).max(param.min))
    }
}

pub fn add(bank: &mut Bank) {
    for patch in [
        one(),
        pair(),
        two(),
        skins("drum_skins").0,
        slide(),
        metal(),
        hand(),
        wood(),
        shaken(),
    ] {
        bank.patch(patch);
    }
    let mut drums: Vec<Drum> = Vec::new();
    for (program, name, text) in drums_kits::KITS {
        let first = drums.len();
        let mut node = "";
        let hand = drums_hand::KITS.iter().find(|(kit, _)| kit == program);
        let hand = hand.map_or("", |(_, text)| text);
        for line in text.lines().chain(hand.lines()) {
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if !line.starts_with(' ') {
                let drum = Drum::read(line, &drums);
                drums.push(drum);
                continue;
            }
            let drum = drums.last_mut().expect("a drum before its settings");
            for word in line.split_whitespace() {
                match word.split_once('=') {
                    Some((key, value)) => drum.put(node, key, value),
                    None => node = word,
                }
            }
        }
        let keys: Vec<Value> = drums[first..].iter().filter_map(Drum::entry).collect();
        let mut kit = json!({"program": program, "name": name, "keys": keys});
        if *program > 0 {
            // What a kit does not name, it has from the Standard one.
            kit["base"] = json!(0);
        }
        bank.kit(kit);
    }
}
