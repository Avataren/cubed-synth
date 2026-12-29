//! The patches of the AdLib sounds: the node with the chip, whose settings a voice has.

use cubed_dsp::PortId;
use serde_json::json;

use super::arpeggio;
use super::patch::{knob, By, Patch};

/// Every patch is there for a voice with much feedback and, as `-calm`, for one with little or none.
pub fn patches() -> Vec<Patch> {
    let mut all = Vec::new();
    for calm in ["", "-calm"] {
        for kind in [Kind::One, Kind::Two, Kind::Side] {
            let name = format!("{}{calm}", kind.name());
            let with = |name: &str| voice(name, kind, calm.is_empty());
            all.push(with(&name));
            all.push(arpeggio(with(&format!("{name}-arpeggio"))));
        }
    }
    all.push(voice("opl-drum", Kind::Drum, true));
    all.push(voice("opl-cymbal", Kind::Cymbal, true));
    all
}

/// What the knobs find to move.
#[derive(Clone, Copy, PartialEq)]
enum Kind {
    /// A voice with operators that bend others.
    One,
    /// Two of them side by side.
    Two,
    /// Operators that are all heard, and bend at most themselves.
    Side,
    /// A drum that plays the same note for every key.
    Drum,
    /// The metal of the chip's cymbal and hi-hat.
    Cymbal,
}

impl Kind {
    fn name(self) -> &'static str {
        match self {
            Kind::One => "opl",
            Kind::Two => "opl-two",
            Kind::Side => "opl-side",
            Kind::Drum => "opl-drum",
            Kind::Cymbal => "opl-cymbal",
        }
    }
}

/// How many steps of the level the brightness and the resonance go up or down. A step is 0.75 dB.
/// (`REACH` in `src/midi/classics/opl/mod.rs` is the two together.)
const BRIGHTER: f32 = 12.0;
const RICHER: f32 = 6.0;
/// What so many steps up and down are of the setting's range.
const fn share(steps: f32) -> f32 {
    2.0 * steps / 126.0
}
/// How far the metal's filter opens or closes, in octaves.
const OCTAVES: f32 = 2.5;

/// The brightness of a channel is how loud the operators are that bend others. The resonance is
/// the feedback, from none to twice as much, or from the little there is to four more; and as it is
/// not heard where the operator that has it bends little, it takes that up and down a little too.
/// (The chip has whole numbers of it, so that what the knob adds at rest, just under a half, is nothing.)
fn voice(name: &str, kind: Kind, much: bool) -> Patch {
    let mut p = Patch::new(name);
    // Loud inside, and as much softer after it (`INSIDE` in `src/midi/classics/opl/mod.rs`): a
    // voice is over when it falls below a fixed level, and a release is heard for longer.
    let chip = p.add(
        "opl",
        "OPL",
        json!({ "gain": 1.0, "modulation": -BRIGHTER - RICHER }),
    );
    let feedback = PortId::FeedbackMod;
    // (Its setting goes from 0 to 7.)
    let step = |steps: f32| steps / 7.0;
    match (kind, much) {
        // Only the feedback is there to be brighter with: the two knobs share it.
        (Kind::Side, false) => {
            p.knob_cubed(knob::BRIGHTNESS, &chip, feedback, By::Add, step(2.0));
            p.knob_cubed(knob::RESONANCE, &chip, feedback, By::Add, step(1.8));
        }
        (Kind::Side, true) => {
            p.knob_cubed(knob::BRIGHTNESS, &chip, feedback, By::Add, step(3.8));
            p.knob(knob::RESONANCE, &chip, feedback, By::Times, 2.0);
        }
        (Kind::Cymbal, _) => (),
        (_, much) => {
            let bent = PortId::ParamMod1;
            p.knob(knob::BRIGHTNESS, &chip, bent, By::Add, share(BRIGHTER));
            p.knob(knob::RESONANCE, &chip, bent, By::Add, share(RICHER));
            if much {
                p.knob(knob::RESONANCE, &chip, feedback, By::Times, 2.0);
            } else {
                p.knob_cubed(knob::RESONANCE, &chip, feedback, By::Add, step(3.8));
            }
        }
    }
    // Two voices go further apart. (The setting goes from -100 to 100.)
    let apart = |p: &mut Patch| p.knob(knob::BREATH, &chip, PortId::ParamMod2, By::Add, 0.1);
    match kind {
        Kind::One => {
            let far = share(BRIGHTER);
            p.knob(knob::BREATH, &chip, PortId::ParamMod1, By::Add, far);
        }
        Kind::Two => apart(&mut p),
        Kind::Side => {
            apart(&mut p);
            p.knob(knob::BREATH, &chip, feedback, By::Add, step(3.0));
        }
        // Its note goes up, by seven semitones.
        Kind::Drum | Kind::Cymbal => p.knob(knob::BREATH, &chip, PortId::DetuneMod, By::Add, 7.0),
    }
    if kind != Kind::Cymbal {
        p.out(&chip, 4.0);
        return p;
    }
    // The hi-hat and the cymbal of the chip are on one side of zero for most of the time: a struck
    // one is a thump of a few hertz as well, four times as strong as the metal, which a filter
    // takes away.
    let clear = json!({
        "filter_type": "HighPass",
        "cutoff": 300.0 / OCTAVES.exp2(),
        "gain": 1.0,
        "response": "Exact",
    });
    let thin = p.add("filter", "Without the thump", clear);
    let twice = 2.0 * OCTAVES;
    p.knob(knob::BRIGHTNESS, &thin, PortId::CutoffMod, By::Add, twice);
    p.knob(knob::RESONANCE, &thin, PortId::ResonanceMod, By::Add, 0.8);
    p.mono(&chip, &thin, 1.0);
    p.out_mono(&thin, 4.0);
    p
}
