//! The patches of the Casio CZ-101: its node, whose settings a voice has all of.

use cubed_dsp::PortId;
use serde_json::json;

use super::patch::{knob, By, Patch};

pub fn patches() -> Vec<Patch> {
    // In the second the lines work on each other, and there is one more thing to turn.
    vec![lines("lines", false), lines("modulated", true)]
}

/// The brightness of a channel is how far the waves are bent, what the instrument has for a
/// filter; the resonance, if it has something to do, how much one line does to the other.
fn lines(name: &str, modulated: bool) -> Patch {
    let mut p = Patch::new(name);
    // Loud inside, and as much softer after it (`INSIDE` in `classics/cz101/mod.rs`): a voice is
    // over when it falls below a fixed level, and a release is heard for longer than that.
    let cz = p.add("phase_distortion", "CZ", json!({ "gain": 1.0 }));
    p.knob(knob::BRIGHTNESS, &cz, PortId::ParamMod1, By::Times, 2.0);
    if modulated {
        p.knob(knob::RESONANCE, &cz, PortId::ParamMod4, By::Times, 2.0);
    }
    p.out(&cz, 4.0);
    p
}
