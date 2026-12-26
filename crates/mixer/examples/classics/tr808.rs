//! The patches of the Roland TR-808.

use cubed_dsp::PortId;
use serde_json::json;

use super::patch::{knob, By, Node, Patch};

pub fn patches() -> Vec<Patch> {
    vec![single(), layered()]
}

/// One of the circuits, straight to the output. How hard it is hit is the height of its trigger,
/// so half of the level's answer to the velocity is made in there and a sound has
/// `"dynamics": 0.5`.
fn single() -> Patch {
    let mut p = Patch::new("circuit");
    let drum = circuit(&mut p, "Drum");
    p.out_mono(&drum, 1.0);
    p
}

/// Two of them at once, as one lays them over each other on the machine.
fn layered() -> Patch {
    let mut p = Patch::new("layers");
    for name in ["Drum", "Top"] {
        let drum = circuit(&mut p, name);
        p.out_mono(&drum, 1.0);
    }
    p
}

/// The brightness turns the tone knob from end to end, the resonance the decay; at rest both
/// stand where the sound has them.
fn circuit(p: &mut Patch, name: &str) -> Node {
    let node = p.add("tr808", name, json!({}));
    p.knob(knob::BRIGHTNESS, &node, PortId::ParamMod2, By::Times, 2.0);
    p.knob(knob::RESONANCE, &node, PortId::ParamMod3, By::Times, 2.0);
    node
}
