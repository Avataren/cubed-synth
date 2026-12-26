//! The patches of the Yamaha TX81Z: its synthesis is all in one node, `fm4`, whose settings a
//! voice has all of.

use cubed_dsp::PortId;
use serde_json::json;

use super::arpeggio;
use super::patch::{knob, By, Node, Patch};

pub fn patches() -> Vec<Patch> {
    let one = |name: &str| {
        let mut one = Patch::new(name);
        let fm = instrument(&mut one, "TX81Z");
        one.out(&fm, 4.0);
        one
    };

    // Two voices, as two instruments of a performance play them: one on each side.
    let mut two = Patch::new("tx81z-two");
    let mixer = two.mixer();
    for (name, near, far) in [("TX81Z", 0.92, 0.39), ("Second TX81Z", 0.39, 0.92)] {
        let fm = instrument(&mut two, name);
        let out = (&fm, PortId::AudioOutput0);
        for (side, level) in [(PortId::AudioInput0, near), (PortId::AudioInput1, far)] {
            two.connect(out, (&mixer, side), By::Add, 2.8 * level, 0);
        }
    }

    // The eight instruments of a performance, each on the side it says itself.
    let mut eight = Patch::new("tx81z-eight");
    for nth in 1..=8 {
        let fm = instrument(&mut eight, &format!("TX81Z {nth}"));
        eight.out(&fm, 4.0);
    }
    vec![one("tx81z"), two, eight, arpeggio(one("tx81z-arpeggio"))]
}

/// The node, loud inside (`INSIDE` in `src/midi/classics/tx81z/mod.rs`), with the brightness of
/// a channel on how deep its operators bend each other and the wheel on its LFO. It counts as
/// coarsely as the instrument.
fn instrument(p: &mut Patch, name: &str) -> Node {
    let fm = p.add("fm4", name, json!({ "gain": 1.0, "converter": true }));
    p.knob(knob::BRIGHTNESS, &fm, PortId::ParamMod1, By::Times, 2.0);
    p.knob(knob::WHEEL, &fm, PortId::ParamMod4, By::Add, 1.0);
    fm
}
