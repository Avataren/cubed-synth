//! The patches of the Roland TB-303: the instrument alone, and with what is put behind it.

use cubed_dsp::PortId;
use serde_json::json;

use super::patch::{knob, By, Node, Patch};

pub fn patches() -> Vec<Patch> {
    vec![panel(), pedal(), echo(), amp(), moves()]
}

/// The octaves that breath makes the decay longer by, over those of the decay's range: two, so up to
/// four times as long.
const LONGER: f32 = 2.0 / 7.381;

/// The instrument, with four of its knobs on the controllers. Brightness and resonance turn theirs
/// from one end of the panel to the other, from wherever a sound has them: a controller at rest is in
/// the middle, where a hand leaves its knob alone.
///
/// It has one voice wherever it is played: with more, notes that overlap would not slide, and an accent
/// would leave nothing behind for the next note.
fn acid(p: &mut Patch) -> Node {
    p.voices(1);
    let acid = p.add(
        "acid",
        "Acid",
        json!({ "gain": 1.0, "cutoff_hand": 0.0, "resonance_hand": 0.0 }),
    );
    p.knob(knob::BRIGHTNESS, &acid, PortId::ModIndex, By::Add, 1.0);
    p.knob(knob::RESONANCE, &acid, PortId::WetDryMix, By::Add, 1.0);
    p.knob(knob::WHEEL, &acid, PortId::EnvelopeMod, By::Add, 0.7);
    p.knob(knob::BREATH, &acid, PortId::ParamMod1, By::Add, LONGER);
    acid
}

/// The instrument and nothing else.
fn panel() -> Patch {
    let mut p = Patch::new("panel");
    let acid = acid(&mut p);
    p.out_mono(&acid, 1.0);
    p
}

/// A distortion pedal behind it.
fn driven(p: &mut Patch) -> Node {
    let acid = acid(p);
    let pedal = p.add(
        "shaper",
        "Pedal",
        json!({ "shape": "Soft", "drive": 0.5, "tone": 5000.0, "gain": 0.6 }),
    );
    p.mono(&acid, &pedal, 1.0);
    p.out_mono(&pedal, 1.0);
    acid
}

fn pedal() -> Patch {
    let mut p = Patch::new("pedal");
    driven(&mut p);
    p
}

/// The pedal, turned down as far as it goes if a sound does not say otherwise, and an echo.
fn echo() -> Patch {
    let mut p = Patch::new("echo");
    driven(&mut p);
    p.add(
        "tape_delay",
        "Echo",
        json!({ "time": 360.0, "feedback": 0.45, "mix": 0.25, "low_cut": 250.0, "high_cut": 4000.0,
                "ping_pong": 1.0 }),
    );
    p
}

/// An amplifier for a guitar.
fn amp() -> Patch {
    let mut p = Patch::new("amp");
    let acid = acid(&mut p);
    p.out_mono(&acid, 1.0);
    p.add(
        "amp",
        "Amplifier",
        json!({ "character": "Crunch", "drive": 0.5, "cabinet": "Closed 4x12" }),
    );
    p
}

/// A hand on the cutoff: up to eight positions, a beat each, for as long as the key is held.
fn moves() -> Patch {
    let mut p = Patch::new("moves");
    let acid = driven(&mut p);
    let moves = p.add(
        "stages",
        "Moves",
        json!({ "mode": "Steps", "count": 8, "rate": 2.0833, "glide": 1.0, "level1": 0.0,
                "level2": 0.0, "level3": 0.0 }),
    );
    p.wire(&moves, &acid, PortId::CutoffMod, By::Add, 0.25);
    p
}
