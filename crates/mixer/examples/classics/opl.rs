//! The patches of the AdLib sounds: the node with the chip, whose settings a voice has.

use cubed_dsp::PortId;
use serde_json::json;

use super::patch::{knob, By, Patch};

pub fn patches() -> Vec<Patch> {
    let mut p = Patch::new("opl");
    let chip = p.add("opl", "OPL", json!({ "gain": 0.5 }));
    p.knob(knob::BRIGHTNESS, &chip, PortId::ParamMod1, By::Add, 0.25);
    p.knob(knob::RESONANCE, &chip, PortId::FeedbackMod, By::Add, 0.5);
    p.out(&chip, 1.0);
    vec![p]
}
