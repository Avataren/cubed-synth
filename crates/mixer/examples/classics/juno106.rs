//! The patches of the Roland Juno-106.

use cubed_dsp::PortId;
use serde_json::json;

use super::arpeggio;
use super::patch::{knob, By, Patch};

pub fn patches() -> Vec<Patch> {
    // All six voices on a key, a node each: their oscillators run by themselves, so they add up
    // as they do in the instrument.
    let six: Vec<String> = (1..=6).map(|n| format!("Juno-106 {n}")).collect();
    let six: Vec<&str> = six.iter().map(String::as_str).collect();
    let one = ["Juno-106"];
    vec![
        juno("juno", &one),
        juno("juno-unison", &six),
        arpeggio(juno("juno-arpeggio", &one)),
        arpeggio(juno("juno-unison-arpeggio", &six)),
    ]
}

/// The whole instrument: voices with all its sliders, and the chorus behind them. A sound is
/// what a program sets of it.
fn juno(name: &str, voices: &[&str]) -> Patch {
    let mut p = Patch::new(name);
    for name in voices {
        let voice = p.add("dco_voice", name, json!({ "gain": 1 }));
        // Eight times as loud as a program is heard (`INSIDE` in `classics/juno106/mod.rs`): a
        // voice ends where it falls below a fixed level, and a long release is heard for longer
        // than that.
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
    }
    p.add("bbd_chorus", "Chorus", json!({}));
    p
}
