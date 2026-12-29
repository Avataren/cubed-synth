//! Electric guitars and basses, played on one string model: programs 26 to 37 but for the
//! upright bass (32), and what else can be done with a string, a magnet and a loud amplifier.
//!
//! The string has the velocity itself (how far it is pulled, whether it then hits the frets,
//! how sharp it starts), so the programs have `"dynamics": 0`. Those with a distorting amplifier
//! have 1: it makes soft and loud alike, and a soft stroke is to come out of it softer.

use cubed_dsp::PortId::{
    CutoffMod, FeedbackMod, GainMod, GlobalFrequency, ParamMod2, ParamMod3, ParamMod4,
    ResonanceMod, WetDryMix,
};
use serde_json::{json, Value};

use super::patch::{knob, By, Node, Patch};
use super::Bank;

pub fn add(bank: &mut Bank) {
    guitars(bank);
    basses(bank);
    more_guitars(bank);
    more_basses(bank);
}

/// The settings of the second after those of the first.
fn with(base: Value, more: Value) -> Value {
    let mut all = base;
    let map = all.as_object_mut().expect("settings");
    map.extend(more.as_object().expect("settings").clone());
    all
}

/// Changes of the string, as an entry has them.
fn set(string: Value) -> Vec<Value> {
    let settings = string.as_object().expect("settings").iter();
    settings
        .map(|(key, value)| json!(["String", key, value]))
        .collect()
}

/// A string that is all of its voice. Controller 74 opens the tone and hardens the pick, 71
/// makes the coil sing. (With both at rest a good stroke has the tone nearly three times as far
/// open as `tone` says, and the pick a tenth harder than `hardness`.)
fn string(p: &mut Patch, settings: Value) -> Node {
    let base = json!({
        "velocity": 1.0, "vel_hardness": 0.7, "decay": 9.0, "damping": 0.5, "turn": 0.4,
        "tension": 0.25, "action": 0.75, "clatter": 0.5, "release": 0.07, "near": 0.35,
        "gain": 0.5, "scratch_speed": true,
    });
    let string = p.add("fretted", "String", with(base, settings));
    let velocity = p.velocity();
    p.wire(&velocity, &string, CutoffMod, By::Add, 0.12);
    p.knob(knob::BRIGHTNESS, &string, CutoffMod, By::Add, 0.3);
    p.knob(knob::BRIGHTNESS, &string, ParamMod3, By::Add, 0.2);
    p.knob(knob::RESONANCE, &string, ResonanceMod, By::Times, 2.0);
    string
}

/// A solid instrument, straight into the desk or into an amplifier. All its strings go into the
/// same one: chords through it growl as one.
fn electric(name: &str, amp: Option<Value>, settings: Value) -> (Patch, Node) {
    let mut p = Patch::new(name);
    let string = string(&mut p, settings);
    p.out_mono(&string, 1.0);
    if let Some(amp) = amp {
        p.add("amp", "Amplifier", amp);
    }
    (p, string)
}

fn guitars(bank: &mut Bank) {
    // A single coil by the bridge and new strings, without an amplifier.
    let direct = json!({
        "position": 0.06, "hardness": 0.8, "pickup": 0.03, "tone": 7000, "peak": 0.45,
        "scratch": 0.1, "decay": 12.0, "damping": 0.15,
    });
    let direct = bank.patch(electric("fretted_direct", None, direct).0);
    let clean = json!({
        "character": "Clean", "drive": 0.45, "bass": -3, "cabinet": "Open 1x12", "level": -10,
    });
    let jazz = json!({
        "position": 0.18, "hardness": 0.5, "pickup": 0.2, "humbucker": 1.0, "tone": 1600,
        "peak": 0.25, "damping": 0.25, "decay": 14.0, "scratch": 0.08,
    });
    let jazz = bank.patch(electric("fretted_jazz", Some(clean), jazz).0);
    let bridge = json!({
        "position": 0.1, "hardness": 0.7, "pickup": 0.07, "humbucker": 1.0, "tone": 1700,
        "peak": 0.45, "scratch": 0.03, "decay": 45.0, "damping": 0.18, "near": 0.45,
        "gain": 1.4,
    });
    // For the feedback: bright strings that ring for a minute, and one amplifier far over the
    // top. (It squeezes what it gets, so the string makes less of the velocity.) The growl stays
    // as long as the note, for soft strokes too. The highs push it harder than the lows, or a
    // line would come out quieter than the chords under it.
    let hot = json!({
        "velocity": 0.7, "decay": 60.0, "damping": 0.08, "tone": 2400, "release": 0.045,
        "pickup": 0.06, "gain": 0.65,
    });
    let lead = json!({
        "character": "Lead", "drive": 0.8, "tight": 250, "bass": 1, "middle": 4, "level": -15.8,
    });
    let (mut p, node) = electric("fretted_lead", Some(lead), with(bridge, hot));
    let pitch = p.pitch();
    p.connect(
        (&pitch, GlobalFrequency),
        (&node, GainMod),
        By::Add,
        0.0016,
        0,
    );
    let lead = bank.patch(p);

    // The two that chords are played on have a tube for each string before the amplifier: it does
    // half of the work, and what is left for all strings together leaves a chord its notes. (Tubes
    // squeeze what they get, so the string makes less of the velocity here.)
    let own = json!({
        "position": 0.238, "hardness": 0.56, "pickup": 0.085, "humbucker": 0.89, "tone": 1390,
        "peak": 0.43, "scratch": 0.009, "decay": 60.0, "damping": 0.02, "release": 0.031,
        "turn": 0.5, "near": 0.1, "angle": 0.32, "prompt": 0.18, "stiffness": 0.31,
        "velocity": 0.6, "gain": 0.94, "drive": 0.57,
    });
    let amp = json!({
        "character": "Crunch", "drive": 0.75, "tight": 256, "bass": -8, "middle": -0.64,
        "treble": -4.7, "mix": 0.93, "level": -8.9,
    });
    let overdrive = bank.patch(electric("fretted_overdrive", Some(amp), own).0);
    // (A part of it goes past the amplifier into the desk, as is done for a tighter bottom.)
    let own = json!({
        "position": 0.067, "hardness": 0.49, "pickup": 0.05, "humbucker": 0.79, "tone": 3550,
        "peak": 0.43, "scratch": 0.009, "decay": 60.0, "damping": 0.02, "release": 0.023,
        "turn": 0.0, "near": 0.4, "angle": 0.5, "stiffness": 0.32, "velocity": 0.35,
        "gain": 0.66, "drive": 0.46,
    });
    let amp = json!({
        "character": "Lead", "drive": 0.21, "tight": 60, "bass": 8, "middle": -2.3,
        "treble": 8, "mix": 0.69, "level": -14.3,
    });
    let (mut p, node) = electric("fretted_distortion", Some(amp), own);
    let pitch = p.pitch();
    p.connect(
        (&pitch, GlobalFrequency),
        (&node, GainMod),
        By::Add,
        0.0016,
        0,
    );
    let distortion = bank.patch(p);

    let mut on = |program: i32, patch: &str, gain: f64, dynamics: i32, string: Value| {
        bank.program(json!({
            "program": program, "patch": patch, "gain": gain, "dynamics": dynamics,
            "polyphony": 8, "vibrato": {"wheel": 0.6}, "set": set(string),
        }));
    };
    on(26, &jazz, 0.67, 0, json!({}));
    on(27, &direct, 0.6, 0, json!({}));
    // Old wound strings under a palm that all but rests on them: the highs are gone at once, the
    // note itself stays.
    let muted = json!({
        "position": 0.148, "hardness": 0.462, "mute": 0.098, "pickup": 0.103,
        "humbucker": 0.383, "tone": 2150, "peak": 0.47, "scratch": 0.069, "decay": 38.6,
        "damping": 0.54, "release": 0.224, "turn": 0.0, "tension": 0.0, "near": 0.307,
        "angle": 0.247, "action": 0.88, "clatter": 0.31, "prompt": 0.067, "stiffness": 0.041,
        "vel_hardness": 0.6, "velocity": 0.8,
    });
    on(28, &direct, 0.241, 0, muted);
    on(29, &overdrive, 0.556, 1, json!({}));
    on(30, &distortion, 0.995, 1, json!({}));
    // A finger laid lightly on a quarter of the open string: two octaves above it, and behind
    // that what the finger lets through of the string itself, for its first moments.
    let harmonics = json!({
        "harmonic": 4, "detune_semi": 24, "touch": 0.43, "position": 0.225, "hardness": 0.67,
        "pickup": 0.1165, "humbucker": 0.1, "tone": 2320, "peak": 0.22, "scratch": 0.0,
        "decay": 53.0, "damping": 0.028, "release": 0.124, "turn": 0.056, "tension": 0.078,
        "near": 0.0, "angle": 0.277, "action": 1.0, "clatter": 0.415, "stiffness": 0.46,
    });
    on(31, &direct, 0.653, 0, harmonics);

    // Variations of GS and GM2.
    let funk = json!({
        "position": 0.09, "hardness": 0.8, "mute": 0.17, "pickup": 0.06, "second": 0.13,
        "blend": 0.5, "tone": 3500, "decay": 5.0, "release": 0.04, "damping": 0.35,
        "velocity": 0.85,
    });
    bank.program(json!({
        "program": 28, "bank": 8, "also": [[121, 1]], "name": "Funk Guitar", "patch": direct,
        "gain": 0.43, "dynamics": 0, "polyphony": 8, "vibrato": {"wheel": 0.6},
        "set": set(funk),
    }));
    let feedback = json!({
        "feedback": 1.0, "feedback_partial": 2, "bloom": 0.9, "pickup": 0.1,
    });
    bank.program(json!({
        "program": 31, "bank": 8, "also": [[121, 1]], "name": "Guitar Feedback", "patch": lead,
        "gain": 0.8, "dynamics": 1, "polyphony": 8, "vibrato": {"wheel": 0.6},
        "set": set(feedback),
    }));
}

// ---------------------------------------------------------------------------
// Basses

/// Four strings, the lowest an E.
fn bass(name: &str, amp: Option<Value>, settings: Value) -> (Patch, Node) {
    let base = json!({
        "lowest": 28, "position": 0.14, "hardness": 0.45, "pickup": 0.11, "humbucker": 0.3,
        "tone": 1800, "peak": 0.35, "decay": 14.0, "damping": 0.3, "action": 0.68,
        "scratch": 0.08, "release": 0.06, "tension": 0.35,
    });
    electric(name, amp, with(base, settings))
}

/// A bass without its middle, as those who slap set it. With a `snap` the string cracks on the
/// frets, louder and brighter than what stays.
/// `snap`: how long the first moment is, and how much louder and brighter.
fn slapped(name: &str, snap: Option<[f32; 3]>, settings: Value, hollow: Value) -> Patch {
    let (mut p, string) = bass(name, None, settings);
    if let Some([decay, louder, brighter]) = snap {
        let snap = json!({"attack": 0.001, "decay": decay, "sustain": 0.0, "release": 0.05});
        let snap = p.add("envelope", "Snap", snap);
        p.wire(&snap, &string, GainMod, By::Add, louder);
        p.wire(&snap, &string, CutoffMod, By::Add, brighter);
    }
    p.add("equalizer", "Hollow", hollow);
    p
}

fn bass_entry(program: u8, patch: &str, gain: f64, changes: Value) -> Value {
    json!({
        "program": program, "patch": patch, "gain": gain, "dynamics": 0, "polyphony": 6,
        "reverb": 0.25, "chorus": 0.5, "set": set(changes),
    })
}

fn basses(bank: &mut Bank) {
    let electric = bank.patch(bass("fretted_bass", None, json!({})).0);
    // Two fingertips near the bridge, a coil that sings: a hard stroke falls deep in its first
    // moments, as the neck takes the swing into it.
    let fingers = json!({
        "position": 0.062, "hardness": 0.31, "vel_hardness": 0.4, "mute": 0.018,
        "pickup": 0.256, "humbucker": 0.456, "tone": 1150, "peak": 0.645, "scratch": 0.07,
        "decay": 60.0, "damping": 0.48, "release": 0.115, "turn": 0.308, "tension": 0.363,
        "near": 0.475, "angle": 0.325, "action": 0.56, "clatter": 0.288, "prompt": 0.188,
        "stiffness": 0.38,
    });
    bank.program(bass_entry(33, &electric, 0.659, fingers));
    let pick = json!({
        "position": 0.093, "hardness": 1.0, "vel_hardness": 1.0, "pickup": 0.13,
        "humbucker": 0.7, "tone": 780, "peak": 0.39, "scratch": 0.015, "decay": 60.0,
        "damping": 0.0, "release": 0.051, "turn": 0.0, "tension": 0.33, "near": 0.41,
        "angle": 0.2, "action": 0.65, "clatter": 0.49, "stiffness": 0.0,
    });
    bank.program(bass_entry(34, &electric, 0.551, pick));

    // The fingerboard is so near that the string sings against it (the "mwah").
    let fretless = json!({
        "board": "Bare wood", "position": 0.1145, "hardness": 0.2, "vel_hardness": 0.3,
        "mute": 0.007, "pickup": 0.23, "humbucker": 0.86, "tone": 700, "peak": 0.56,
        "scratch": 0.0, "decay": 60.0, "damping": 0.275, "release": 0.022, "turn": 0.0,
        "tension": 0.103, "near": 0.256, "angle": 0.253, "action": 0.66, "clatter": 0.23,
        "prompt": 0.111, "stiffness": 0.28,
    });
    let mut entry = bass_entry(35, &electric, 0.728, fretless);
    entry["vibrato"] = json!({"rate": 4.8, "depth": 7, "delay": 0.45});
    entry["chorus"] = json!(1.0);
    bank.program(entry);

    // A broad thumb stroke near the end of the neck: the string comes down on every fret,
    // each once a stroke, so that it cracks and is in tune from the start.
    let thumb = json!({
        "strike": 0.75, "position": 0.353, "hardness": 0, "angle": 0.95, "scratch": 0.029,
        "frets": "Each, once a stroke", "top": 1,
        "action": 0.111, "clatter": 0.005, "impact": 1, "rasp": 0.32, "rasp_time": 0.02,
        "pickup": 0.163, "second": 0.055, "blend": 0.522, "humbucker": 0, "near": 0.24,
        "tone": 1286, "peak": 0.477, "damping": 0.229, "decay": 18.5, "tension": 0.16,
        "turn": 0.3, "stiffness": 0.432, "velocity": 0.8, "vel_hardness": 0.32,
        "detune_cents": -2.5,
    });
    let hollow = json!({
        "low_freq": 230, "low_gain": 8.53, "mid1_freq": 111, "mid1_gain": -6.76, "mid1_q": 1.99,
        "mid2_freq": 1630, "mid2_gain": -12, "mid2_q": 0.465,
        "high_freq": 5500, "high_gain": 3.47, "high_cut": 11000,
    });
    let thumb = bank.patch(slapped(
        "bass_thumb",
        Some([0.146, 0.317, 0.376]),
        thumb,
        hollow,
    ));
    let mut entry = bass_entry(36, &thumb, 0.7614, json!({}));
    entry["dynamics"] = json!(0.19);
    bank.program(entry);

    // A finger pulls the string away from the frets near the bridge. It strikes them
    // on the return trip, after the first sound of the release.
    let torn = json!({
        "strike": 0, "position": 0.105, "hardness": 0.826, "angle": 0.6, "scratch": 0.02,
        "frets": "Each, once a stroke", "top": 1,
        "action": 0.087, "clatter": 0.048, "impact": 1, "rasp": 0, "rasp_time": 0.017,
        "pickup": 0.138, "humbucker": 0, "near": 0.372, "tone": 1812, "peak": 0.131,
        "damping": 0.28, "decay": 7.5, "turn": 0.2, "tension": 0.236, "stiffness": 0.337,
        "velocity": 0.93, "vel_hardness": 0.34, "detune_cents": -1,
    });
    let hollow = json!({
        "low_freq": 78.2, "low_gain": -9.1, "mid1_freq": 513, "mid1_gain": -13.2, "mid1_q": 0.904,
        "mid2_freq": 2660, "mid2_gain": -16.2, "mid2_q": 0.3,
        "high_freq": 3290, "high_gain": -16.3, "high_cut": 8000,
    });
    let torn = bank.patch(slapped("bass_torn", None, torn, hollow));
    let mut entry = bass_entry(37, &torn, 4.2045, json!({}));
    entry["dynamics"] = json!(0.41);
    bank.program(entry);
}

// ---------------------------------------------------------------------------
// Beyond General MIDI

fn more_guitars(bank: &mut Bank) {
    // A steel bar on ten strings, a foot on the volume: the note comes without its beginning.
    let bar = json!({
        "board": "Bare wood", "action": 1.0, "clatter": 0.0, "position": 0.09, "hardness": 0.6,
        "pickup": 0.06, "tone": 2200, "peak": 0.4, "decay": 30.0, "damping": 0.25, "turn": 0.6,
        "scratch": 0.02, "tension": 0.05, "release": 0.35, "near": 0.2,
    });
    let (mut p, _) = electric("fretted_steel", None, bar);
    p.amp(
        "Pedal",
        json!({"attack": 0.22, "attackCurve": 2.0, "sustain": 1.0, "release": 0.6}),
    );
    let steel = bank.patch(p);
    bank.program(json!({
        "program": 26, "bank": 8, "also": [[121, 1]], "name": "Pedal Steel", "patch": steel,
        "gain": 0.52, "dynamics": 0, "polyphony": 10,
        "vibrato": {"rate": 5.4, "depth": 7, "delay": 0.5}, "set": [],
    }));

    let clean = |drive: f64, cabinet: &str| {
        json!({
            "character": "Clean", "drive": drive, "bass": -2, "cabinet": cabinet, "level": -10.4,
        })
    };
    // A single coil by the bridge, thick strings struck hard: they start sharp. The wheel is the
    // arm.
    let surf = json!({
        "position": 0.055, "hardness": 0.9, "pickup": 0.05, "tone": 3200, "peak": 0.6,
        "scratch": 0.08, "decay": 9.0, "damping": 0.3, "tension": 0.5, "near": 0.5,
        "action": 0.65, "gain": 0.8,
    });
    let surf = bank.patch(electric("fretted_surf", Some(clean(0.65, "Open 1x12")), surf).0);
    bank.program(json!({
        "program": 27, "bank": 64, "name": "Surf Guitar", "patch": surf, "gain": 0.49,
        "dynamics": 0, "polyphony": 8, "vibrato": {"rate": 4.6, "wheel": 1.4}, "set": [],
    }));
    // Two coils that hear the same wave one after the other: what lies between them is gone.
    // The wheel turns the mix to the one at the neck.
    let quack = json!({
        "position": 0.09, "hardness": 0.85, "pickup": 0.06, "second": 0.15, "blend": 0.5,
        "tone": 6500, "peak": 0.4, "scratch": 0.1, "decay": 11.0, "damping": 0.15, "near": 0.4,
    });
    let (mut p, node) = electric("fretted_quack", None, quack);
    p.knob(knob::WHEEL, &node, WetDryMix, By::Add, 0.5);
    let quack = bank.patch(p);
    bank.program(json!({
        "program": 27, "bank": 65, "name": "Between Two Pickups", "patch": quack, "gain": 0.63,
        "dynamics": 0, "polyphony": 8, "vibrato": {"wheel": 0}, "set": [],
    }));
    let twelve = json!({
        "course": "Two, an octave apart", "spread": 5.0, "position": 0.07, "hardness": 0.85,
        "pickup": 0.045, "second": 0.15, "blend": 0.25, "tone": 7000, "peak": 0.45,
        "scratch": 0.1, "decay": 12.0, "damping": 0.15,
    });
    let twelve = bank.patch(electric("fretted_twelve", None, twelve).0);
    bank.program(json!({
        "program": 27, "bank": 66, "name": "Electric 12-string", "patch": twelve, "gain": 0.66,
        "dynamics": 0, "polyphony": 6, "vibrato": {"wheel": 0.6}, "set": [],
    }));

    // A glass tube over the strings: no fret, no steps, and it hisses along the winding.
    let glass = json!({
        "board": "Bare wood", "action": 1.0, "clatter": 0.0, "position": 0.12, "hardness": 0.45,
        "pickup": 0.09, "humbucker": 0.6, "tone": 1500, "peak": 0.45, "decay": 25.0,
        "damping": 0.35, "scratch": 0.06, "feedback": 0.55, "feedback_partial": 1, "bloom": 1.5,
        "gain": 1.2, "release": 0.12,
    });
    let crunch = json!({
        "character": "Crunch", "drive": 0.55, "tight": 130, "bass": -3, "level": -11.5,
    });
    let slide = bank.patch(electric("fretted_slide", Some(crunch.clone()), glass).0);
    bank.program(json!({
        "program": 29, "bank": 64, "name": "Slide Guitar", "patch": slide, "gain": 1.48,
        "dynamics": 1, "polyphony": 2, "mono": true, "legato": true, "glide": 0.11,
        "vibrato": {"rate": 5.6, "depth": 13, "delay": 0.35}, "set": [],
    }));

    // Nothing plucks: a coil drives the string that another one hears, until it stands. The
    // wheel moves it nearer, and the string growls against the frets.
    let bow = json!({
        "feedback": 1.0, "feedback_partial": 1, "bloom": 0.45, "position": 0.3,
        "hardness": 0.0, "pickup": 0.12, "humbucker": 1.0, "tone": 1700, "peak": 0.35,
        "decay": 30.0, "damping": 0.3, "scratch": 0.0, "velocity": 0.35, "vel_hardness": 0.0,
        "gain": 1.0, "release": 0.15, "action": 0.35, "near": 0.6,
    });
    let warm = json!({
        "character": "Crunch", "drive": 0.35, "tight": 90, "bass": -2, "level": -10.4,
    });
    let (mut p, node) = electric("fretted_bow", Some(warm), bow);
    p.amp(
        "Swell",
        json!({"attack": 0.3, "attackCurve": 1.0, "sustain": 1.0, "release": 0.3}),
    );
    p.knob_down(knob::WHEEL, &node, ParamMod4, By::Add, 0.35);
    let bow = bank.patch(p);
    bank.program(json!({
        "program": 29, "bank": 65, "name": "Electric Bow", "patch": bow, "gain": 0.62,
        "dynamics": 0.6, "polyphony": 2, "mono": true, "legato": true, "glide": 0.05,
        "vibrato": {"rate": 5.3, "depth": 6, "delay": 0.6, "wheel": 0.4}, "set": [],
    }));

    // The palm by the bridge, down-strokes, seven strings. The wheel lifts the palm.
    let chug = json!({
        "position": 0.07, "hardness": 0.95, "pickup": 0.05, "humbucker": 1.0,
        "tone": 2400, "peak": 0.4, "decay": 12.0, "damping": 0.3, "scratch": 0.13, "near": 0.5,
        "gain": 1.7, "lowest": 35, "release": 0.03, "tension": 0.35,
    });
    let high = json!({
        "character": "Lead", "drive": 0.62, "tight": 190, "bass": 2, "middle": -3, "treble": 1,
        "level": -8.5,
    });
    let (mut p, node) = electric("fretted_chug", Some(high), chug);
    p.knob_down(knob::WHEEL, &node, ParamMod2, By::Add, 0.55);
    let chug = bank.patch(p);
    bank.program(json!({
        "program": 30, "bank": 64, "also": [[121, 2]], "name": "Palm-muted Metal", "patch": chug,
        "gain": 1.13, "dynamics": 1, "polyphony": 8, "vibrato": {"wheel": 0}, "set": [],
    }));

    // One string and an amplifier turned up until it answers: a held note goes over into its
    // octave. The wheel is the step nearer to it.
    let singing = json!({
        "position": 0.13, "hardness": 0.6, "pickup": 0.13, "humbucker": 1.0, "tone": 1500,
        "peak": 0.4, "decay": 25.0, "damping": 0.3, "scratch": 0.03, "near": 0.5,
        "feedback": 0.45, "feedback_partial": 2, "bloom": 0.7, "gain": 1.3, "release": 0.09,
    });
    let loud = json!({
        "character": "Lead", "drive": 0.5, "tight": 120, "bass": -1, "middle": 3, "level": -13,
    });
    let (mut p, node) = electric("fretted_singing", Some(loud), singing);
    p.knob(knob::WHEEL, &node, FeedbackMod, By::Add, 0.55);
    let singing = bank.patch(p);
    bank.program(json!({
        "program": 30, "bank": 8, "also": [[121, 1]], "name": "Singing Lead", "patch": singing,
        "gain": 0.69, "dynamics": 1, "polyphony": 2, "mono": true, "legato": true, "glide": 0.03,
        "vibrato": {"rate": 5.5, "depth": 9, "delay": 0.45, "wheel": 0.8}, "set": [],
    }));
}

fn more_basses(bank: &mut Bank) {
    // Two hands that only tap: the string is thrown on the fret it is to sound from.
    let tapped = json!({
        "strike": 0.85, "position": 0.48, "hardness": 0.42, "action": 0.55, "clatter": 0.6,
        "pickup": 0.09, "second": 0.17, "blend": 0.4, "humbucker": 0.0, "tone": 2600,
        "peak": 0.35, "damping": 0.3, "decay": 16.0, "lowest": 24, "scratch": 0.0,
        "release": 0.05, "tension": 0.2,
    });
    let tapped = bank.patch(bass("fretted_tapped", None, tapped).0);
    let entry = |program: u8, number: Value, name: &str, patch: &str, more: Value| {
        let mut all = json!({
            "program": program, "bank": number, "name": name, "patch": patch, "gain": 1.0,
            "dynamics": 0, "polyphony": 6, "reverb": 0.25, "chorus": 0.5, "set": [],
        });
        let map = all.as_object_mut().expect("an entry");
        map.extend(more.as_object().expect("an entry").clone());
        all
    };
    bank.program(entry(
        33,
        json!(65),
        "Tapped Stick",
        &tapped,
        json!({"gain": 0.72, "polyphony": 8, "vibrato": {"wheel": 0.6}}),
    ));

    // Flat old strings, a thumb far from the bridge, and the tone shut: hardly more than the
    // fundamental, with the tension's drop at its beginning.
    let deep = json!({
        "position": 0.4, "hardness": 0.05, "pickup": 0.4, "humbucker": 1.0, "tone": 230,
        "peak": 0.2, "damping": 0.75, "decay": 9.0, "action": 1.0, "clatter": 0.0,
        "tension": 0.75, "scratch": 0.0, "near": 0.6, "release": 0.09, "lowest": 23,
    });
    let deep = bank.patch(bass("fretted_deep", None, deep).0);
    bank.program(entry(
        33,
        json!(64),
        "Sub Dub Bass",
        &deep,
        json!({"gain": 0.58, "mono": true, "polyphony": 2, "glide": 0.05, "chorus": 0.0}),
    ));

    let grit = json!({
        "position": 0.09, "hardness": 0.9, "pickup": 0.1, "tone": 1300, "peak": 0.35,
        "damping": 0.3, "decay": 20.0, "action": 0.55, "clatter": 0.55, "scratch": 0.08,
        "gain": 1.0,
    });
    let stack = json!({
        "character": "Crunch", "drive": 0.8, "tight": 150, "bass": 3, "middle": 3, "treble": 4,
        "cabinet": "Bass 8x10", "level": -11.5, "mix": 0.8,
    });
    let grit = bank.patch(bass("fretted_grit", Some(stack), grit).0);
    bank.program(entry(
        34,
        json!(64),
        "Gritty Picked Bass",
        &grit,
        json!({"dynamics": 1}),
    ));

    // The wheel lays the string down on the frets: from a clean slap to a growl.
    let growl = json!({
        "strike": 0.4, "position": 0.3, "hardness": 0.85, "action": 0.17, "clatter": 0.7,
        "pickup": 0.16, "second": 0.08, "blend": 0.5, "humbucker": 0.0, "tone": 3500,
        "peak": 0.4, "damping": 0.4, "tension": 0.35, "scratch": 0.07, "decay": 14.0,
    });
    let (mut p, node) = bass("fretted_growl", None, growl);
    p.knob_down(knob::WHEEL, &node, ParamMod4, By::Add, 0.45);
    let growl = bank.patch(p);
    bank.program(entry(
        36,
        json!(64),
        "Growling Slap Bass",
        &growl,
        json!({"gain": 0.62, "vibrato": {"wheel": 0}}),
    ));

    // An upright bass played for dancing: the string is torn off the fingerboard and claps back
    // on it. The wheel lets it lie lower.
    let torn = json!({
        "board": "Bare wood", "body": 0.6, "body_size": 5.0, "position": 0.24,
        "hardness": 0.45, "strike": 0.4, "angle": 0.9, "action": 0.12, "clatter": 1.0,
        "pickup": 0.06, "tone": 5000,
        "damping": 0.6, "decay": 5.0, "turn": 0.6, "scratch": 0.03, "stiffness": 0.35,
        "tension": 0.35, "lowest": 28, "release": 0.07,
    });
    let mut p = Patch::new("fretted_torn");
    let node = string(&mut p, torn);
    p.out(&node, 1.0);
    p.knob_down(knob::WHEEL, &node, ParamMod4, By::Add, 0.25);
    let torn = bank.patch(p);
    bank.program(entry(
        32,
        json!(64),
        "Slapped Upright Bass",
        &torn,
        json!({"gain": 0.95, "vibrato": {"wheel": 0}}),
    ));

    // The stay of a bridge, struck with a spanner: so stiff that the highs of the blow arrive
    // long before its lows, and every round trip draws them further apart.
    let cable = json!({
        "strike": 0.9, "position": 0.04, "hardness": 1.0, "pickup": 0.02, "second": 0.45,
        "blend": 0.4, "humbucker": 0.0, "stiffness": 1.0, "tone": 7000, "peak": 0.2,
        "damping": 0.1, "decay": 30.0, "turn": 1.0, "tension": 0.7, "action": 1.0,
        "clatter": 0.0, "scratch": 0.0, "near": 0.7, "lowest": 12, "detune_semi": -12,
        "release": 3.0,
    });
    let cable = bank.patch(bass("fretted_cable", None, cable).0);
    bank.program(entry(
        37,
        json!(64),
        "Bridge Cable",
        &cable,
        json!({"gain": 0.3, "reverb": 1.0, "vibrato": {"wheel": 1.0}}),
    ));
}
