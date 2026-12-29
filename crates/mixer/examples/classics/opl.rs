//! The patches of the AdLib sounds: the node with the chip, whose settings a voice has.

use cubed_dsp::PortId;
use serde_json::json;

use super::arpeggio;
use super::patch::{knob, By, Patch};

pub fn patches() -> Vec<Patch> {
    vec![
        voice("opl", Breath::Bends),
        voice("opl-two", Breath::Spreads),
        voice("opl-drum", Breath::Nothing),
        voice("opl-cymbal", Breath::Nothing),
        arpeggio(voice("opl-arpeggio", Breath::Bends)),
        arpeggio(voice("opl-two-arpeggio", Breath::Spreads)),
    ]
}

/// What the fourth macro does.
#[derive(PartialEq)]
enum Breath {
    /// The operators bend each other more.
    Bends,
    /// Two voices side by side go further apart.
    Spreads,
    Nothing,
}

/// How many steps of the level the brightness goes up or down, and what that is of the setting's
/// range. A step is 0.75 dB. (`REACH` in `src/midi/classics/opl/mod.rs` is the same.)
const REACH: f32 = 12.0;
const SHARE: f32 = 2.0 * REACH / 126.0;

/// The brightness of a channel is how loud the operators are that bend others. The resonance is
/// the feedback, from none to twice as much: a sound whose first operator has none keeps it so.
/// The hi-hat and the cymbal of the chip are on one side of zero for most of the time: a struck one
/// is a thump of a few hertz as well, four times as strong as the metal, which a filter takes away.
fn voice(name: &str, breath: Breath) -> Patch {
    let mut p = Patch::new(name);
    // Loud inside, and as much softer after it (`INSIDE` in `src/midi/classics/opl/mod.rs`): a
    // voice is over when it falls below a fixed level, and a release is heard for longer.
    let chip = p.add("opl", "OPL", json!({ "gain": 1.0, "modulation": -REACH }));
    p.knob(knob::BRIGHTNESS, &chip, PortId::ParamMod1, By::Add, SHARE);
    p.knob(knob::RESONANCE, &chip, PortId::FeedbackMod, By::Times, 2.0);
    match breath {
        Breath::Bends => p.knob(knob::BREATH, &chip, PortId::ParamMod1, By::Add, SHARE),
        // (The setting goes from -100 to 100.)
        Breath::Spreads => p.knob(knob::BREATH, &chip, PortId::ParamMod2, By::Add, 0.1),
        Breath::Nothing => (),
    }
    if name == "opl-cymbal" {
        let clear = json!({
            "filter_type": "HighPass", "cutoff": 300.0, "gain": 1.0, "response": "Exact",
        });
        let thin = p.add("filter", "Without the thump", clear);
        p.mono(&chip, &thin, 1.0);
        p.out_mono(&thin, 4.0);
    } else {
        p.out(&chip, 4.0);
    }
    p
}
