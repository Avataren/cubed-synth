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
        // A program's gain goes into the amplifier, so the volume behind it is its own.
        let (drive, volume) = if program == 18 { (30, -5.5) } else { (9, 0.0) };
        let speaker = set("rotary", json!({"speed": rest, "drive": drive}));
        let volume = set(
            "equalizer",
            json!({"active": program == 18, "level": volume}),
        );
        let changes = [set("Wheels", wheels), speaker, volume].concat();
        bank.program(json!({
            "program": program, "patch": tonewheel, "gain": gain, "dynamics": 0.8, "polyphony": 10,
            "vibrato": {"wheel": 0}, "wheel": [["rotary", "speed", rest, other]],
            "set": changes,
        }));
    };
    let (slow, fast) = (["Slow", "Fast"], ["Fast", "Slow"]);
    // Octaves on a full bottom: clear in the middle of a song.
    let drawbar = json!({
        "drawbar_16": 7, "drawbar_5_1_3": 2, "drawbar_8": 8, "drawbar_4": 8, "drawbar_2_2_3": 2,
        "drawbar_2": 6, "drawbar_1": 5,
    });
    organ(16, slow, 0.85, drawbar);
    // A voice cannot know whether it is the first of a phrase, so every note has the
    // percussion: less of it than the organ's.
    let percussive = json!({
        "drawbar_16": 6, "drawbar_5_1_3": 6, "drawbar_8": 6, "drawbar_4": 8, "drawbar_2_2_3": 4,
        "drawbar_2": 3, "percussion": 2, "click": 0.8,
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
            "release": 0.015, "tilted": true, "tilt": 0.0, "gain": 0.5,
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
    let harmonica = bank.patch(harmonica());
    let harmonium = bank.patch(harmonium());
    bank.program(json!({
        "program": 20, "patch": harmonium, "gain": 0.87, "vibrato": {"wheel": 0.5},
    }));
    let mut both = |program: i32, gain: f64, first: Value, second: Value| {
        let changes = [set("Reed", first), set("Second", second)].concat();
        bank.program(json!({
            "program": program, "patch": free, "gain": gain, "vibrato": {"wheel": 0.5},
            "set": changes,
        }));
    };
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

/// A harmonium: a row of reeds at 8' and one at 4', in a wooden box that rounds off what is
/// high, so the top of the keyboard sings where the bottom buzzes.
fn harmonium() -> Patch {
    let mut p = Patch::new("harmonium");
    let (velocity, pitch) = (p.velocity(), p.pitch());
    let mixer = p.mixer();
    let rows = [
        // Partials enough that a note of the bass still speaks at 2 kHz.
        ("Eight", 0, -2, 28, 5.0, 0.5, [0.8, 0.5]),
        ("Four", 1, 2, 14, 8.0, 0.2, [0.5, 0.8]),
    ];
    for (name, octave, cents, partials, tilt, gain, [left, right]) in rows {
        let reed = p.add(
            "harmonic",
            name,
            json!({
                "mode": "Spectrum", "partials": partials, "tilt": tilt, "comb_depth": 0.8,
                "comb_spacing": 12, "comb_phase": 0.5, "attack": 0.05, "release": 0.18,
                "bloom": 0.2, "shimmer": 0.1, "shimmer_rate": 0.6, "detune_oct": octave,
                "detune_cents": cents, "gain": gain,
            }),
        );
        p.knob_down(knob::BRIGHTNESS, &reed, PortId::ParamMod1, By::Add, 0.083);
        // The tilt is 6 dB an octave more at C6 than in the bass.
        let hz = (&pitch, PortId::GlobalFrequency);
        p.connect(hz, (&reed, PortId::ParamMod1), By::Add, 0.000_25, 0);
        p.wire(&velocity, &reed, PortId::ParamMod1, By::Add, -0.05);
        p.wire(&reed, &mixer, PortId::AudioInput0, By::Add, left);
        p.wire(&reed, &mixer, PortId::AudioInput1, By::Add, right);
    }
    p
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
    let clean = json!({
        "character": "Clean", "drive": 0.5, "bass": -3, "cabinet": "Open 1x12", "level": -8,
    });
    let clean = bank.patch(electric("guitar_electric", clean));
    let overdriven =
        json!({"character": "Crunch", "drive": 0.6, "treble": -2, "middle": -1.5, "level": -11.5});
    let overdriven = bank.patch(electric("guitar_overdriven", overdriven));
    let distorted = json!({"character": "Lead", "drive": 0.35, "tight": 110, "level": -12.5});
    let distorted = bank.patch(electric("guitar_distorted", distorted));

    let mut guitar =
        |program: i32, patch: &str, gain: f64, string: Value, amp: Option<(f64, f64)>| {
            let mut changes = set("String", string);
            if let Some((cutoff, level)) = amp {
                changes.push(json!(["Tone", "cutoff", cutoff]));
                changes.push(json!(["amp", "level", level]));
            }
            bank.program(json!({
                "program": program, "patch": patch, "gain": gain, "polyphony": 8,
                "vibrato": {"wheel": 0.6}, "set": changes,
            }));
        };
    let soft = json!({"buzz": 0.0, "pickup": 0.0, "mute": 0.0, "release": 0.05787, "release_noise": 0.2341, "decay": 10.5, "decay_key": 0.7, "damping": 0.44, "hardness": 0.78, "position": 0.3, "coupling": 0.1, "body": 0.45, "body_size": 0.85, "stiffness": 0.06, "knock": 0.25, "noise": 0.2, "vel_hardness": 0.9});
    guitar(24, &nylon, 0.8435, soft, None);
    guitar(25, &acoustic, 1.29, json!({}), None);
    let jazz = json!({
        "position": 0.25, "hardness": 0.45, "damping": 0.28, "decay": 9, "decay_key": 0.5,
        "pickup": 0.09, "release": 0.08,
    });
    guitar(26, &clean, 1.0, jazz, Some((620.0, -10.0)));
    guitar(27, &clean, 1.0, json!({}), Some((1050.0, -10.0)));
    let muted = json!({
        "position": 0.18, "hardness": 0.5, "vel_hardness": 0.9, "damping": 0.45, "decay": 5.5,
        "decay_key": 0.36, "coupling": 0.5, "noise": 0.25, "knock": 0.2, "mute": 0.34,
        "release_noise": 0.03,
    });
    guitar(28, &clean, 1.2, muted, Some((800.0, -11.5)));
    // A loud amplifier holds a string for as long as it swings at all: notes last far
    // longer than on their own, high ones too.
    let held = json!({
        "position": 0.07, "damping": 0.2, "decay": 25, "decay_key": 0.15, "coupling": 0.05,
        "release": 0.1, "release_noise": 0.02,
    });
    guitar(29, &overdriven, 1.0, held.clone(), Some((1300.0, -11.5)));
    guitar(30, &distorted, 1.0, held, Some((1300.0, -12.5)));
    // A finger on the middle of a string that is stopped an octave lower: it sounds as written.
    let harmonics = json!({"position": 0.13, "harmonic": 2, "detune_oct": -1, "decay": 14});
    guitar(31, &clean, 0.85, harmonics, Some((1500.0, -5.0)));

    // Variations of GS and GM2.
    let mut other = |[program, gs, gm2]: [i32; 3], name: &str, patch: &str, gain: f64, string| {
        let mut changes = set("String", string);
        if patch == clean {
            changes.push(json!(["amp", "level", -11.5]));
        }
        bank.program(json!({
            "program": program, "bank": gs, "also": [[121, gm2]], "name": name, "patch": patch,
            "gain": gain, "polyphony": 8, "vibrato": {"wheel": 0.6}, "set": changes,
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
    let funk = json!({
        "position": 0.2, "decay": 6, "mute": 0.15, "pickup": 0.08, "noise": 0.25,
        "release_noise": 0.04,
    });
    other([28, 8, 1], "Funk Guitar", &clean, 1.2, funk);
    let feedback = json!({
        "harmonic": 2, "position": 0.12, "damping": 0.2, "decay": 60, "decay_key": 0, "coupling": 0,
        "release": 0.1, "release_noise": 0.02,
    });
    other([31, 8, 1], "Guitar Feedback", &distorted, 0.8, feedback);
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

/// A solid guitar, its pickup and the one amplifier all its strings share. A program's
/// `gain` is how hard the strings drive it; the amplifier's `level` is how loud it is.
fn electric(name: &str, amp: Value) -> Patch {
    let mut p = Patch::new(name);
    let string = plucked(
        &mut p,
        json!({
            "position": 0.09, "hardness": 0.6, "damping": 0.3, "decay": 11, "decay_key": 0.25,
            "coupling": 0.14, "stiffness": 0.4, "noise": 0.18, "knock": 0.03, "pickup": 0.15,
            "release": 0.2, "body": 0, "width": 0, "gain": 0.7,
        }),
    );
    // The coil of a pickup has a resonance.
    let tone = p.add(
        "zdf_filter",
        "Tone",
        json!({"model": "Clean 12 dB", "cutoff": 1050, "resonance": 0.3}),
    );
    tone_knobs(&mut p, &tone, 1.0);
    // Over the string's own, up to an octave and a bit between a soft stroke and a hard one.
    let velocity = p.velocity();
    p.wire(&velocity, &tone, PortId::CutoffMod, By::Add, 0.12);
    p.mono(&string, &tone, 1.0);
    p.out_mono(&tone, 1.0);
    p.add("amp", "Amplifier", amp);
    p
}
