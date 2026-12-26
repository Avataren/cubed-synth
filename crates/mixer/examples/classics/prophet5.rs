//! The patches of the Sequential Circuits Prophet-5.

use serde_json::json;

use super::patch::Patch;

pub fn patches() -> Vec<Patch> {
    vec![plain()]
}

/// A stand-in: a saw and a level.
fn plain() -> Patch {
    let mut p = Patch::new("plain");
    let saw = p.add("va_oscillator", "Saw", json!({}));
    p.amp(
        "Level",
        json!({ "attack": 0.005, "decay": 0.3, "sustain": 0.3, "release": 0.1 }),
    );
    p.out(&saw, 0.3);
    p
}
