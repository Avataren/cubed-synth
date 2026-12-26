//! The patches of the Roland Juno-106.

use cubed_dsp::PortId;
use serde_json::json;

use super::arpeggio;
use super::patch::{knob, By, Patch};

pub fn patches() -> Vec<Patch> {
    vec![juno("juno"), arpeggio(juno("juno-arpeggio"))]
}

/// The whole instrument: a voice with all its sliders, and the chorus behind the voices. A
/// sound is what a program sets of it.
fn juno(name: &str) -> Patch {
    let mut p = Patch::new(name);
    let voice = p.add("dco_voice", "Juno-106", json!({ "gain": 1 }));
    // Eight times as loud as a program is heard (`INSIDE` in `classics/juno106/mod.rs`): a voice
    // ends where it falls below a fixed level, and a long release is heard for longer than that.
    p.out_mono(&voice, 4.0);
    // At rest these are at a half: once, then, what the sliders say.
    p.knob(knob::BRIGHTNESS, &voice, PortId::CutoffMod, By::Times, 2.0);
    p.knob(
        knob::RESONANCE,
        &voice,
        PortId::ResonanceMod,
        By::Times,
        2.0,
    );
    p.add("bbd_chorus", "Chorus", json!({}));
    p
}
