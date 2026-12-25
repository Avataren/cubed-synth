//! Organs and guitars: programs 16 to 31.

use cubed_dsp::PortId;
use serde_json::{json, Value};

use super::patch::{knob, By, Node, Patch};
use super::Bank;

pub fn add(bank: &mut Bank) {
    organs(bank);
    reeds(bank);
    guitars(bank);
}

/// The settings of one node that a program changes, as a bank's `set` has them.
fn set(node: &str, settings: Value) -> Vec<Value> {
    let settings = settings.as_object().expect("settings").clone();
    let change = |(key, value)| json!([node, key, value]);
    settings.into_iter().map(change).collect()
}

/// Brightness (controller 74) on a cutoff: from the filter's own setting up by twice
/// `octaves`, so it rests that many above it. Resonance (71) goes from none to twice
/// its own.
fn tone_knobs(p: &mut Patch, filter: &Node, octaves: f32) {
    let reach = 0.2 * octaves;
    p.knob(knob::BRIGHTNESS, filter, PortId::CutoffMod, By::Add, reach);
    p.knob(
        knob::RESONANCE,
        filter,
        PortId::ResonanceMod,
        By::Times,
        2.0,
    );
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
        let speaker = set("rotary", json!({"speed": rest}));
        let changes = [set("Wheels", wheels), speaker].concat();
        bank.program(json!({
            "program": program, "patch": tonewheel, "gain": gain, "dynamics": 0.8, "polyphony": 10,
            "vibrato": {"wheel": 0}, "wheel": [["rotary", "speed", rest, other]],
            "set": changes,
        }));
    };
    let (slow, fast) = (["Slow", "Fast"], ["Fast", "Slow"]);
    let drawbar = json!({
        "drawbar_16": 8, "drawbar_5_1_3": 4, "drawbar_8": 7, "drawbar_4": 5, "drawbar_2": 3,
    });
    organ(16, slow, 0.4, drawbar);
    // A voice cannot know whether it is the first of a phrase, so every note has the
    // percussion: less of it than the organ's, over full drawbars.
    let percussive = json!({
        "drawbar_16": 7, "drawbar_5_1_3": 5, "drawbar_8": 5, "drawbar_4": 7, "drawbar_2_2_3": 6,
        "drawbar_2": 1, "drawbar_1_3_5": 1, "drawbar_1_1_3": 2, "percussion": 2,
    });
    organ(17, slow, 0.62, percussive);
    let rock = json!({
        "drawbar_16": 6, "drawbar_5_1_3": 7, "drawbar_8": 8, "drawbar_4": 6, "drawbar_2_2_3": 6,
        "drawbar_2": 7, "drawbar_1_3_5": 5, "drawbar_1_1_3": 7, "drawbar_1": 7,
    });
    organ(18, fast, 0.38, rock);
    let church = bank.patch(church());
    bank.program(json!({
        "program": 19, "patch": church, "gain": 0.44, "dynamics": 0.8, "reverb": 1.6, "chorus": 0.3,
        "vibrato": {"wheel": 0.3},
    }));
    bank.program(json!({
        "program": 19, "bank": 8, "also": [[121, 1]], "name": "Church Organ, 16'", "patch": church,
        "gain": 0.4, "dynamics": 0.8, "reverb": 1.6, "chorus": 0.3, "vibrato": {"wheel": 0.3},
        "set": [["Foundations", "drawbar_16", 7], ["Mixture", "gain", 0.3]],
    }));
}

/// A tonewheel organ and its rotary speaker.
fn tonewheel() -> Patch {
    let mut p = Patch::new("organ_tonewheel");
    let wheels = p.add(
        "harmonic",
        "Wheels",
        json!({
            "percussion_level": 0.9, "percussion_decay": 0.8, "click": 0.5, "leakage": 0.6,
            "release": 0.1,
        }),
    );
    let tone = p.add(
        "zdf_filter",
        "Tone",
        json!({"model": "Clean 12 dB", "cutoff": 350, "resonance": 0.05, "key_track": 0.8}),
    );
    tone_knobs(&mut p, &tone, 2.0);
    p.mono(&wheels, &tone, 1.0);
    p.out_mono(&tone, 1.0);
    p.add("rotary", "Rotary", json!({"drive": 21}));
    p
}

/// Flue pipes in two groups: foundations up to the twelfth, slow to speak, and over
/// them, quicker, the fifteenth with its harmonics for a mixture. The brightness
/// controller draws the second group and the wind.
fn church() -> Patch {
    let mut p = Patch::new("organ_church");
    let low = p.add(
        "harmonic",
        "Foundations",
        json!({
            "drawbar_16": 0, "drawbar_5_1_3": 0, "drawbar_8": 7, "drawbar_4": 8, "drawbar_2_2_3": 6,
            "drawbar_1_1_3": 6, "click": 0, "leakage": 0, "attack": 0.09, "release": 0.9,
            "width": 0.6,
        }),
    );
    let high = p.add(
        "harmonic",
        "Mixture",
        json!({
            "mode": "Spectrum", "partials": 20, "tilt": 5, "odd_even": -0.8, "comb_depth": 0.9,
            "comb_spacing": 4, "comb_phase": 0, "detune_cents": 3, "attack": 0.1, "release": 0.9,
            "bloom": -0.2, "gain": 0.22,
        }),
    );
    tilt_knob(&mut p, &high);
    p.knob(knob::BRIGHTNESS, &high, PortId::GainMod, By::Swing, 2.0);
    p.out(&low, 1.0);
    p.out(&high, 1.0);
    // The wind, most of it as a pipe begins to speak. Noise never ends by itself, so
    // this envelope is also what ends the voice: its release is as long as the pipes'.
    let wind = p.add(
        "noise",
        "Wind",
        json!({"is_enabled": true, "noiseType": "Pink", "gain": 0}),
    );
    let speech = p.add(
        "envelope",
        "Speech",
        json!({"attack": 0.02, "decay": 0.3, "sustain": 0.5, "release": 0.9}),
    );
    p.wire(&speech, &wind, PortId::GainMod, By::Add, 0.05);
    p.knob(knob::BRIGHTNESS, &wind, PortId::GainMod, By::Times, 2.0);
    p.out_mono(&wind, 1.0);
    p
}

// ---------------------------------------------------------------------------
// Free reeds

fn reeds(bank: &mut Bank) {
    let free = bank.patch(free_reeds());
    let harmonica = bank.patch(harmonica());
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
    let accordion = json!({
        "tilt": 4, "odd_even": 0.33, "comb_depth": 0.41, "comb_spacing": 10.7, "comb_phase": 0.56,
        "bloom": 0.6, "attack": 0.035, "sustain": 0.75, "decay": 1.8,
    });
    both(21, 0.76, accordion.clone(), accordion);
    // The second reed is an octave up and in tune: dry.
    let octave = json!({"detune_cents": 1, "detune_oct": 1, "gain": 0.32});
    both(23, 1.1, json!({}), octave);
    bank.program(json!({
        "program": 22, "patch": harmonica, "gain": 0.54,
        "vibrato": {"depth": 6, "delay": 0.5, "rate": 5.2, "wheel": 0.7},
    }));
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

/// A reed and the breath over it.
fn harmonica() -> Patch {
    let mut p = Patch::new("harmonica");
    let reed = p.add(
        "blown_bowed",
        "Reed",
        json!({
            "model": "Cone", "pressure": 0.85, "position": 0.9, "size": 0.55, "body": 0.05,
            "brightness": 0.48, "noise": 0.1, "bite": 0.45, "attack": 0.055, "release": 0.08,
        }),
    );
    p.knob(knob::BRIGHTNESS, &reed, PortId::ParamMod2, By::Add, 0.4);
    p.knob(knob::BREATH, &reed, PortId::ParamMod3, By::Add, 0.12);
    p.out(&reed, 1.0);
    p
}

// ---------------------------------------------------------------------------
// Guitars

fn guitars(bank: &mut Bank) {
    let acoustic = bank.patch(acoustic());
    let nylon = bank.patch(nylon());

    let mut guitar = |program: i32, patch: &str, gain: f64, string: Value| {
        bank.program(json!({
            "program": program, "patch": patch, "gain": gain, "polyphony": 8,
            "vibrato": {"wheel": 0.6}, "set": set("String", string),
        }));
    };
    let soft = json!({"buzz": 0.0, "pickup": 0.0, "mute": 0.0, "release": 0.05787, "release_noise": 0.2341, "decay": 10.5, "decay_key": 0.7, "damping": 0.44, "hardness": 0.78, "position": 0.3, "coupling": 0.1, "body": 0.45, "body_size": 0.85, "stiffness": 0.06, "knock": 0.25, "noise": 0.2, "vel_hardness": 0.9});
    guitar(24, &nylon, 0.8435, soft);
    guitar(25, &acoustic, 1.29, json!({}));

    // Variations of GS and GM2.
    let mut other = |[program, gs, gm2]: [i32; 3], name: &str, patch: &str, gain: f64, string| {
        bank.program(json!({
            "program": program, "bank": gs, "also": [[121, gm2]], "name": name, "patch": patch,
            "gain": gain, "polyphony": 8, "vibrato": {"wheel": 0.6}, "set": set("String", string),
        }));
    };
    let ukulele = json!({
        "position": 0.24, "hardness": 0.55, "damping": 0.45, "decay": 3.5, "noise": 0.12,
        "body": 0.5, "body_size": 0.55, "vel_hardness": 0.9, "release": 0.15,
    });
    other([24, 8, 1], "Ukulele", &acoustic, 1.4, ukulele);
    let twelve = json!({"strings": 2, "spread": 9});
    other([25, 8, 1], "12-string Guitar", &acoustic, 1.55, twelve);
    let mandolin = json!({
        "strings": 2, "spread": 5, "position": 0.11, "decay": 4, "body": 0.4, "body_size": 0.6,
        "release": 0.15,
    });
    other([25, 16, 2], "Mandolin", &acoustic, 1.6, mandolin);
}

/// A plucked string, its tone in the hands of the brightness controller.
fn plucked(p: &mut Patch, settings: Value) -> Node {
    let string = p.add(
        "string",
        "String",
        json!({"vel_level": 0, "vel_hardness": 0.7, "release_noise": 0.12}),
    );
    p.set(&string, settings);
    // The controller rests at a half: what sounds is 0.2 more damped and 0.2 harder than
    // the settings say.
    p.knob_down(knob::BRIGHTNESS, &string, PortId::ParamMod2, By::Add, 0.4);
    p.knob(knob::BRIGHTNESS, &string, PortId::ParamMod3, By::Add, 0.4);
    string
}

/// The strings of a box guitar.
fn boxed() -> Value {
    json!({
        "position": 0.14, "hardness": 0.85, "damping": 0.28, "decay": 13, "decay_key": 0.22,
        "stiffness": 0.25, "coupling": 0.28, "noise": 0.28, "knock": 0.4, "body": 0.22,
        "body_size": 0.88, "width": 0.3, "release": 0.25,
    })
}

/// Box guitars.
fn acoustic() -> Patch {
    let mut p = Patch::new("guitar_acoustic");
    let string = plucked(&mut p, boxed());
    p.out(&string, 1.0);
    p
}

/// A box guitar strung with nylon. The hand plucks nearer the middle of high strings, and
/// thick low ones lose their overtones sooner.
fn nylon() -> Patch {
    let mut p = Patch::new("guitar_nylon");
    let string = plucked(&mut p, boxed());
    p.out(&string, 1.0);
    let hand = p.add(
        "performance",
        "Hand",
        json!({"depth": 0.0, "human": 0.0, "drift_amount": 0.0, "key_centre": 60}),
    );
    let key = PortId::AudioOutput2;
    p.connect((&hand, key), (&string, PortId::ParamMod1), By::Add, 0.06, 0);
    p.connect(
        (&hand, key),
        (&string, PortId::ParamMod2),
        By::Add,
        -0.21,
        0,
    );
    p
}
