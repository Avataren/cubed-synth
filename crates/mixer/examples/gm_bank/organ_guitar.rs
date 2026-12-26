//! Organs and free reeds: programs 16 to 23.

use cubed_dsp::PortId;
use serde_json::{json, Value};

use super::patch::{knob, By, Node, Patch};
use super::Bank;

pub fn add(bank: &mut Bank) {
    organs(bank);
    reeds(bank);
}

/// The settings of one node that a program changes, as a bank's `set` has them.
fn set(node: &str, settings: Value) -> Vec<Value> {
    let settings = settings.as_object().expect("settings").clone();
    let change = |(key, value)| json!([node, key, value]);
    settings.into_iter().map(change).collect()
}

/// Brightness on the tilt of a spectrum: 3 dB an octave each way around 3 more than
/// the `tilt` it is set to.
fn tilt_knob(p: &mut Patch, spectrum: &Node) {
    p.knob_down(knob::BRIGHTNESS, spectrum, PortId::ParamMod1, By::Add, 0.25);
}

// ---------------------------------------------------------------------------
// Organs

fn organs(bank: &mut Bank) {
    let tonewheel = bank.patch(tonewheel());
    // The modulation wheel is the lever of the speaker: over to the other speed.
    let mut organ = |program: i32, [rest, other]: [&str; 2], gain: f64, wheels: Value| {
        // A program's gain goes into the amplifier, so the volume behind it is its own. Driven
        // hard it evens out the strokes, and they have to differ more before it.
        let (drive, volume, dynamics) = if program == 18 {
            (30, -3.5, 1.4)
        } else {
            (9, 0.0, 0.8)
        };
        let speaker = set("rotary", json!({"speed": rest, "drive": drive}));
        let volume = set(
            "equalizer",
            json!({"active": program == 18, "level": volume}),
        );
        let changes = [set("Wheels", wheels), speaker, volume].concat();
        bank.program(json!({
            "program": program, "patch": tonewheel, "gain": gain, "dynamics": dynamics, "polyphony": 10,
            "vibrato": {"wheel": 0}, "wheel": [["rotary", "speed", rest, other]],
            "set": changes,
        }));
    };
    let (slow, fast) = (["Slow", "Fast"], ["Fast", "Slow"]);
    // Octaves on a full bottom: clear in the middle of a song.
    let drawbar = json!({
        "drawbar_16": 7, "drawbar_5_1_3": 2, "drawbar_8": 8, "drawbar_4": 8,
        "drawbar_2": 6, "drawbar_1": 5,
    });
    organ(16, slow, 0.85, drawbar);
    // A voice cannot know whether it is the first of a phrase, so every note has the
    // percussion: less of it than the organ's. The third is in the percussion alone.
    let percussive = json!({
        "drawbar_16": 6, "drawbar_5_1_3": 6, "drawbar_8": 6, "drawbar_4": 8, "drawbar_2": 5,
        "percussion": 2, "click": 0.95,
    });
    organ(17, slow, 1.5, percussive);
    // The lower four, some sparkle, and an amplifier that has enough of it: driven hard,
    // for the overtones that carry a low chord through a song.
    let rock = json!({
        "drawbar_16": 7, "drawbar_5_1_3": 7, "drawbar_8": 8, "drawbar_4": 7, "drawbar_2_2_3": 5,
        "drawbar_2": 4, "drawbar_1_3_5": 3, "drawbar_1_1_3": 4, "drawbar_1": 5, "gain": 1,
    });
    organ(18, fast, 0.44, rock);
    let church = bank.patch(church());
    bank.program(json!({
        "program": 19, "patch": church, "gain": 0.56, "dynamics": 0.8, "reverb": 1.6, "chorus": 0.3,
        "vibrato": {"wheel": 0.3},
    }));
    bank.program(json!({
        "program": 19, "bank": 8, "also": [[121, 1]], "name": "Church Organ, 16'", "patch": church,
        "gain": 0.58, "dynamics": 0.8, "reverb": 1.6, "chorus": 0.3, "vibrato": {"wheel": 0.3},
        "set": [["Pipes", "drawbar_16", 7]],
    }));
}

/// A tonewheel organ and its rotary speaker.
fn tonewheel() -> Patch {
    let mut p = Patch::new("organ_tonewheel");
    let wheels = p.add(
        "harmonic",
        "Wheels",
        json!({
            "percussion_level": 0.8, "percussion_decay": 0.8, "click": 0.7, "leakage": 0.5,
            "release": 0.006, "tilted": true, "tilt": 0.0, "gain": 0.5,
        }),
    );
    // From nothing to 2 dB an octave.
    p.knob_down(knob::BRIGHTNESS, &wheels, PortId::ParamMod1, By::Add, 0.083);
    p.out_mono(&wheels, 1.0);
    // The horn a little nearer than the drum.
    p.add("rotary", "Rotary", json!({"drive": 9, "balance": 0.65}));
    p.add("equalizer", "Volume", json!({"active": false}));
    p
}

/// Principals from 8' up to a mixture, every pipe with its own chiff, its own place in the
/// case and its own hair's breadth from the pitch.
fn church() -> Patch {
    let mut p = Patch::new("organ_church");
    let pipes = p.add(
        "harmonic",
        "Pipes",
        json!({
            "mode": "Pipes", "drawbar_16": 4, "drawbar_5_1_3": 0, "drawbar_8": 8, "drawbar_4": 7,
            "drawbar_2_2_3": 5, "drawbar_2": 6, "drawbar_1_1_3": 5, "drawbar_1": 6, "tilt": 2.0,
            "click": 0.4, "leakage": 0.4, "attack": 0.06, "release": 0.35, "damping": 0.3,
            "width": 0.8, "gain": 0.5,
        }),
    );
    tilt_knob(&mut p, &pipes);
    p.out(&pipes, 1.0);
    p
}

// ---------------------------------------------------------------------------
// Free reeds

fn reeds(bank: &mut Bank) {
    let free = bank.patch(free_reeds());
    let mut both = |program: i32, gain: f64, first: Value, second: Value| {
        let changes = [set("Reed", first), set("Second", second)].concat();
        bank.program(json!({
            "program": program, "patch": free, "gain": gain, "vibrato": {"wheel": 0.5},
            "set": changes,
        }));
    };
    // An 8' and a 4' stop, one pressure, no beating.
    let eight = json!({
        "tilt": 7.8, "odd_even": -0.12, "comb_depth": 0.93, "comb_spacing": 20, "comb_phase": 0.59,
        "detune_cents": -1, "gain": 0.39, "sustain": 1,
    });
    let four = json!({
        "tilt": 10.8, "odd_even": 0.7, "comb_depth": 0.5, "comb_spacing": 18.4, "comb_phase": 0.62,
        "detune_cents": 1, "detune_oct": 1, "sustain": 1,
    });
    both(20, 0.75, eight, four);
}

/// Two reeds on one bellows, some 18 cents apart: a musette. The bellows push at the
/// start of a note.
fn free_reeds() -> Patch {
    let mut p = Patch::new("free_reeds");
    let velocity = p.velocity();
    let mixer = p.mixer();
    for (name, cents, left, right) in [("Reed", -4, 0.8, 0.45), ("Second", 14, 0.45, 0.8)] {
        let reed = p.add(
            "harmonic",
            name,
            json!({
                "mode": "Spectrum", "partials": 24, "tilt": 6, "odd_even": 0.47, "comb_depth": 0.29,
                "comb_spacing": 9.2, "comb_phase": 0.51, "attack": 0.08, "release": 0.25,
                "bloom": 0.23, "sustain": 0.65, "decay": 1.6, "detune_cents": cents,
            }),
        );
        tilt_knob(&mut p, &reed);
        p.wire(&velocity, &reed, PortId::ParamMod1, By::Add, -0.12);
        p.wire(&reed, &mixer, PortId::AudioInput0, By::Add, left);
        p.wire(&reed, &mixer, PortId::AudioInput1, By::Add, right);
    }
    p
}
