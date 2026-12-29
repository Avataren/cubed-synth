//! The patches of the SID sounds: the node with the chip, whose settings a voice has.

use cubed_dsp::PortId;
use serde_json::json;

use super::patch::{knob, By, Patch};

pub fn patches() -> Vec<Patch> {
    let mut p = Patch::new("sid");
    let chip = p.add("sid", "SID", json!({ "gain": 0.5 }));
    p.knob(knob::BRIGHTNESS, &chip, PortId::CutoffMod, By::Add, 0.25);
    p.knob(knob::RESONANCE, &chip, PortId::ResonanceMod, By::Add, 0.5);
    p.out(&chip, 1.0);
    vec![p]
}
