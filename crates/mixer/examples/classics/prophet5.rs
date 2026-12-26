//! The patches of the Sequential Circuits Prophet-5.

use cubed_dsp::PortId;
use serde_json::json;

use super::arpeggio;
use super::patch::{knob, By, Patch};

pub fn patches() -> Vec<Patch> {
    vec![prophet("prophet"), arpeggio(prophet("prophet-arpeggio"))]
}

/// The whole instrument is one node; a sound is what a program sets of it.
fn prophet(name: &str) -> Patch {
    let mut p = Patch::new(name);
    // Of the brightness nothing but the controller: it rests in the middle, where it changes
    // nothing.
    let voice = p.add("polymod", "Prophet", json!({ "gain": 1, "bright": 0 }));
    p.out_mono(&voice, 1.0);
    p.knob(knob::WHEEL, &voice, PortId::ParamMod1, By::Add, 1.0);
    p.knob(knob::BRIGHTNESS, &voice, PortId::ParamMod2, By::Add, 1.0);
    let resonance = PortId::ResonanceMod;
    p.knob(knob::RESONANCE, &voice, resonance, By::Times, 2.0);
    // A breath opens the filter by up to four octaves.
    p.knob(knob::BREATH, &voice, PortId::CutoffMod, By::Add, 4.0);
    p
}
