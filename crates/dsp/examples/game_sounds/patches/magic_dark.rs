//! Curses, spirits and the dead.

mod spirits;

use serde_json::{json, Value};

use super::{rounded, softer, velocity_is_level, Maker};
use crate::patch::{bend, port, By, Node, Patch};

pub const SOUNDS: &[Maker] = &[
    ("curse", curse),
    ("shadow_bolt", shadow_bolt),
    ("life_drain", life_drain),
    ("summon_demon", summon_demon),
    ("ghost_wail", spirits::ghost_wail),
    ("raise_dead", spirits::raise_dead),
    ("dark_ritual", spirits::dark_ritual),
];

/// A course in time that plays to its end: pairs of a level and the seconds to it,
/// each on its own curve (below 0 it hurries towards its end).
fn course(p: &mut Patch, name: &str, points: &[(f64, f64, f64)]) -> Node {
    let node = p.add("stages", name, json!({"count": points.len(), "sustain": 0}));
    for (i, (level, time, curve)) in points.iter().enumerate() {
        let n = i + 1;
        let mut stage = json!({});
        stage[format!("level{n}")] = json!(level);
        stage[format!("time{n}")] = json!(time);
        stage[format!("curve{n}")] = json!(curve);
        p.set(&node, stage);
    }
    node
}

/// Keeps the voice for `seconds` after its short note, at its level almost to the end.
fn lasts(p: &mut Patch, seconds: f64) {
    p.amp(json!({
        "attack": 0, "decay": 0, "sustain": 1, "release": seconds,
        "shape": "Exponential", "releaseCurve": 7,
    }));
}

/// Noise with less of the highs than white: the source of all that breathes.
fn air(p: &mut Patch) -> Node {
    p.add(
        "noise",
        "Air",
        json!({"noiseType": "Pink", "is_enabled": true, "gain": 1, "quality": "Clean"}),
    )
}

/// A random value that wanders, `rate` times a second.
fn wander(p: &mut Patch, name: &str, rate: f64, shape: &str) -> Node {
    p.add(
        "performance",
        name,
        json!({
            "shape": shape, "rate": rate, "delay": 0, "fade": 0, "human": 1,
            "retrigger": false,
        }),
    )
}

/// Breath in a mouth that moves, syllable by syllable, and the hiss of its s and t:
/// the mouth and its teeth, and the two that set how fast it talks.
fn whisper(p: &mut Patch, air: &Node, rate: f64, mouth: Value) -> ([Node; 2], [Node; 2]) {
    let talk = json!({
        "mode": "Steps", "order": "Random", "count": 8, "rate": rate,
        "on_release": "Play on",
    });
    let syllables = p.add("stages", "Syllables", talk.clone());
    p.set(
        &syllables,
        json!({
            "glide": 0.8, "level1": 1, "level2": 0.35, "level3": 0, "level4": 0.75,
            "level5": 0.55, "level6": 0, "level7": 0.9, "level8": 0.15,
        }),
    );
    let consonants = p.add("stages", "Consonants", talk);
    p.set(
        &consonants,
        json!({
            "glide": 0.45, "length": 0.6, "level1": 0, "level2": 1, "level3": 0,
            "level4": 0.15, "level5": 0.5, "level6": 0, "level7": 0, "level8": 0.7,
        }),
    );

    let throat = p.add("formant", "Mouth", mouth);
    // Open where it is loud.
    p.wire(&syllables, &throat, port::M1, By::Add, -0.6);
    p.wire(&syllables, &throat, port::GAIN, By::Times, 1.0);
    p.pair(air, &throat, 1.0);
    let teeth = p.add(
        "zdf_filter",
        "Teeth",
        json!({"model": "Clean 12 dB", "mode": "Band", "cutoff": 5200, "resonance": 0.35}),
    );
    p.wire(&consonants, &teeth, port::GAIN, By::Times, 1.0);
    p.pair(air, &teeth, 1.0);
    ([throat, teeth], [syllables, consonants])
}

fn curse(p: &mut Patch) {
    p.level(0.82);
    p.voices(2);
    velocity_is_level(p);
    lasts(p, 4.0);
    let air = air(p);
    // They close in, faster and faster, and are cut off.
    let near = course(
        p,
        "Closing in",
        &[(0.35, 0.2, 0.0), (1.0, 1.5, -2.0), (0.0, 0.05, 2.0)],
    );
    let ([mouth, teeth], pace) = whisper(
        p,
        &air,
        5.0,
        json!({"vowel": 3.6, "voice": 0.7, "variation": 0.8, "resonance": 1.1, "width": 1}),
    );
    for node in &pace {
        p.wire(&near, node, port::M2, By::Add, 0.16);
    }
    for (node, level) in [(&mouth, 1.6), (&teeth, 0.5)] {
        p.wire(&near, node, port::GAIN, By::Times, 0.5);
        p.turn(1, node, port::GAIN, By::Swing, 1.6);
        p.out(node, level);
    }
    softer(p, &teeth, port::CUTOFF, -0.1);
    softer(p, &mouth, port::M1, 0.15);
    // Three throats a semitone and a tritone apart, that sink and never agree.
    let sink = course(
        p,
        "Sinking",
        &[
            (0.0, 0.3, 0.0),
            (-0.85, 1.35, -1.0),
            (-1.0, 0.1, 0.0),
            (-1.0, 0.4, 0.0),
        ],
    );
    let swell = course(
        p,
        "Swell",
        &[
            (0.0, 0.05, 0.0),
            (0.5, 0.55, -1.0),
            (1.0, 1.05, -1.5),
            (0.0, 0.12, 3.0),
        ],
    );
    let throat = p.add(
        "formant",
        "Throats",
        json!({
            "vowel": 1.7, "voice": 0.25, "shift": -2, "breath": 0.1, "variation": 0.8,
            "width": 0.9, "resonance": 1.4,
        }),
    );
    p.wire(&sink, &throat, port::M1, By::Add, -0.5);
    softer(p, &throat, port::M1, 0.15);
    p.wire(&swell, &throat, port::GAIN, By::Times, 1.0);
    let sway = wander(p, "Sway", 2.5, "Random curve");
    p.wire(&near, &sway, port::M2, By::Add, 0.2);
    for (name, semi, falls, sways) in [
        ("Low throat", 0, 5.0, 0.35),
        ("Sour throat", 1, 7.0, -0.45),
        ("Far throat", 6, 5.0, 0.6),
    ] {
        let voice = p.add(
            "va_oscillator",
            name,
            json!({
                "saw": 0.8, "pulse": 0.4, "pulse_width": 0.3, "unison": 2, "detune": 18,
                "drift": 0.7, "detune_semi": semi, "velocity": 0,
            }),
        );
        p.wire(&sink, &voice, port::DETUNE, By::Add, falls);
        p.wire(&sway, &voice, port::DETUNE, By::Add, sways);
        p.pair(&voice, &throat, 0.5);
    }
    p.out(&throat, 1.35);
    // The seal: a heavy lid, all its boards at once.
    let lid = p.add(
        "particles",
        "Lid",
        json!({
            "mode": "Burst", "delay": 1.76, "time": 0.05, "density": 1300, "cluster": 0,
            "pitch": 170, "spread": 2, "ring": 65, "tone": 0.8, "range": 0.1,
            "glide": -0.3, "width": 0.4, "gain": 1.5,
        }),
    );
    softer(p, &lid, port::M2, -0.05);
    p.turn_bent(0, &lid, port::M2, By::Add, 0.06, bend::INVERT);
    p.out(&lid, 2.0);
    let pitch = p.pitch();
    p.turn_bent(0, &pitch, port::DETUNE, By::Add, 9.0, bend::INVERT);
    p.start(0, 0.6);
    p.start(1, 0.4);
    p.add(
        "space",
        "",
        json!({"style": "Vast", "decay": 2.6, "high_decay": 0.3, "mix": 0.22}),
    );
}

fn shadow_bolt(p: &mut Patch) {
    p.level(0.82);
    p.voices(2);
    velocity_is_level(p);
    lasts(p, 3.5);
    let air = air(p);
    // Drawn in, and let go: what follows waits as long as this takes.
    const DRAW: f64 = 0.42;
    let draw = course(p, "Drawn in", &[(1.0, DRAW, -4.0), (0.0, 0.015, 0.0)]);
    let blow = course(
        p,
        "Thrown",
        &[(0.0, DRAW, 0.0), (1.0, 0.003, 0.0), (0.0, 0.32, 4.0)],
    );
    let away = course(
        p,
        "Away",
        &[
            (0.0, DRAW, 0.0),
            (1.0, 0.03, 0.0),
            (0.4, 0.45, 1.5),
            (0.0, 1.0, 0.5),
        ],
    );
    for node in [&draw, &blow, &away] {
        p.turn(1, node, port::M1, By::Add, 0.17);
    }
    let gasp = p.add(
        "formant",
        "Gasp",
        json!({"vowel": 4, "voice": 0.2, "shift": -9, "resonance": 1.2, "width": 1}),
    );
    p.pair(&air, &gasp, 1.0);
    p.wire(&draw, &gasp, port::M1, By::Add, -0.5);
    p.wire(&draw, &gasp, port::GAIN, By::Times, 1.0);

    // A knot of low tones that tightens, and is heard falling behind.
    let pull = p.add(
        "combine",
        "Pull",
        json!({"op": "Higher of", "b_amount": 0.55}),
    );
    p.wire(&draw, &pull, port::IN, By::Add, 1.0);
    p.wire(&away, &pull, port::IN2, By::Add, 1.0);
    let dark = p.add(
        "zdf_filter",
        "Dark",
        json!({"model": "Clean 24 dB", "cutoff": 130, "resonance": 0.35}),
    );
    p.wire(&pull, &dark, port::CUTOFF, By::Add, 0.27);
    p.connect(
        (&pull, port::OUT),
        (&dark, port::GAIN),
        By::Times,
        1.0,
        bend::SQUARE,
    );
    for (name, semi, up) in [("Knot", 0, 12.0), ("Other knot", 1, 15.0)] {
        let knot = p.add(
            "va_oscillator",
            name,
            json!({
                "saw": 0.6, "pulse": 0.5, "unison": 2, "detune": 25, "detune_semi": semi,
                "velocity": 0,
            }),
        );
        p.wire(&draw, &knot, port::DETUNE, By::Add, up);
        p.wire(&away, &knot, port::DETUNE, By::Add, 12.0);
        p.pair(&knot, &dark, 0.5);
    }

    // It leaves.
    let body = p.add(
        "va_oscillator",
        "Thud",
        json!({
            "saw": 0.45, "triangle": 1, "detune_oct": -1, "detune_semi": -2, "drift": 0,
            "velocity": 0, "phase_reset": true,
        }),
    );
    p.wire(&blow, &body, port::DETUNE, By::Add, 14.0);
    p.wire(&blow, &body, port::GAIN, By::Times, 1.0);
    let push = p.add(
        "zdf_filter",
        "Push",
        json!({"model": "Clean 24 dB", "cutoff": 120}),
    );
    p.pair(&air, &push, 1.0);
    p.wire(&blow, &push, port::CUTOFF, By::Add, 0.4);
    p.connect(
        (&blow, port::OUT),
        (&push, port::GAIN),
        By::Times,
        1.0,
        bend::SQUARE,
    );
    // Torn air.
    let howl = p.add(
        "rotor",
        "Torn air",
        json!({
            "speed": 0.1, "load": 0.9, "tone": 0, "low": 13, "high": 47, "blades": 1,
            "jet": 1, "jet_hz": 800, "whistle": 0.45, "chop": 0.75, "boil": 0.7,
            "uneven": 0.6, "inertia": 0.01, "stop": 3.3, "width": 1,
        }),
    );
    p.wire(&away, &howl, port::M1, By::Add, 0.85);
    let thick = p.add(
        "zdf_filter",
        "Thick air",
        json!({"model": "Clean 12 dB", "cutoff": 900}),
    );
    p.pair(&howl, &thick, 1.0);
    p.wire(&away, &thick, port::CUTOFF, By::Add, 0.15);
    p.wire(&away, &thick, port::GAIN, By::Times, 1.0);
    softer(p, &thick, port::CUTOFF, -0.12);
    softer(p, &push, port::CUTOFF, -0.12);
    p.out(&gasp, 1.2);
    p.out(&dark, 0.75);
    let weight = rounded(p, &[(&body, 1.0), (&push, 3.0), (&thick, 0.8)], 0.3, 1.5);
    p.turn(0, &weight, port::M1, By::Add, 0.4);
    p.turn(0, &push, port::CUTOFF, By::Add, 0.12);
    p.turn(0, &thick, port::CUTOFF, By::Add, 0.1);
    p.start(0, 0.5);
    p.start(1, 0.4);
    p.add(
        "space",
        "",
        json!({"style": "Hall", "decay": 2.0, "high_decay": 0.25, "mix": 0.2}),
    );
}

fn life_drain(p: &mut Patch) {
    p.level(0.81);
    p.voices(1);
    velocity_is_level(p);
    p.amp(json!({"attack": 0.1, "decay": 0, "sustain": 1, "release": 0.4}));

    // Two beats and a rest; between them it is drawn in and swallowed.
    let heart = course(
        p,
        "Heart",
        &[
            (1.0, 0.016, 0.0),
            (0.0, 0.09, 3.0),
            (0.0, 0.11, 0.0),
            (0.6, 0.016, 0.0),
            (0.0, 0.11, 3.0),
            (0.0, 0.55, 0.0),
        ],
    );
    let gulp = course(
        p,
        "Gulp",
        &[(0.08, 0.1, 2.0), (1.0, 0.68, -2.5), (0.0, 0.112, 2.0)],
    );
    for (node, last) in [(&heart, 6), (&gulp, 3)] {
        p.set(
            node,
            json!({"loop": true, "loop_start": 1, "loop_end": last, "time_scale": 0.42}),
        );
        p.turn_bent(0, node, port::M1, By::Add, 0.17, bend::INVERT);
    }
    p.start(0, 0.3);
    let chest = p.add(
        "va_oscillator",
        "Chest",
        json!({
            "saw": 0.5, "triangle": 1, "detune_oct": -1, "detune_semi": -4, "drift": 0, "velocity": 0,
        }),
    );
    p.wire(&heart, &chest, port::DETUNE, By::Add, 12.0);
    p.wire(&heart, &chest, port::GAIN, By::Times, 1.0);
    p.turn(0, &chest, port::GAIN, By::Swing, 0.8);
    p.turn(0, &chest, port::DETUNE, By::Add, 5.0);
    p.set(&chest, json!({"gain": 0.6}));
    // Without it one hears a tick on every beat.
    let ribs = p.add(
        "zdf_filter",
        "Ribs",
        json!({"model": "Clean 24 dB", "cutoff": 260}),
    );
    p.pair(&chest, &ribs, 1.0);
    p.turn(0, &ribs, port::CUTOFF, By::Add, 0.1);
    softer(p, &ribs, port::CUTOFF, -0.1);
    p.out(&ribs, 1.5);

    // The stream.
    let blood = p.add(
        "particles",
        "Blood",
        json!({
            "density": 25, "cluster": 0.3, "pitch": 520, "spread": 1.8, "ring": 16,
            "tone": 1, "glide": 1.1, "range": 0.5, "wash": 0.5, "width": 0.8,
        }),
    );
    p.wire(&gulp, &blood, port::M1, By::Add, 0.25);
    p.wire(&gulp, &blood, port::M2, By::Add, 0.1);
    let gullet = p.add(
        "formant",
        "Gullet",
        json!({"vowel": 4, "voice": 0.2, "shift": -3, "resonance": 1.5, "width": 0.8}),
    );
    p.pair(&blood, &gullet, 0.8);
    softer(p, &gullet, port::M1, 0.15);

    p.wire(&gulp, &gullet, port::M1, By::Add, -0.6);
    p.wire(&gulp, &gullet, port::GAIN, By::Times, 0.6);
    p.turn(1, &gullet, port::GAIN, By::Swing, 0.7);
    p.turn(1, &blood, port::M1, By::Add, 0.15);
    p.start(1, 0.5);
    rounded(p, &[(&gullet, 1.2)], 0.3, 1.0);

    // What is taken: bright, and falling.
    let life = p.add(
        "particles",
        "Life",
        json!({
            "density": 4, "cluster": 0.2, "pitch": 1700, "spread": 1.3, "ring": 130,
            "tone": 1, "glide": -1.6, "range": 0.5, "width": 1,
        }),
    );
    p.wire(&gulp, &life, port::M1, By::Add, 0.2);
    p.wire(&gulp, &life, port::GAIN, By::Times, 1.0);
    p.out(&life, 0.3);
    // Whom it is taken from: two moans, a long one and a short one, in no hurry to
    // come again.
    let pain = wander(p, "Pain", 0.7, "Random curve");
    let moans = course(
        p,
        "Moans",
        &[
            (0.0, 0.7, 0.0),
            (1.0, 0.55, 0.0),
            (0.7, 0.6, 0.0),
            (0.0, 0.9, 1.0),
            (0.0, 1.2, 0.0),
            (0.6, 0.3, 0.0),
            (0.0, 0.7, 1.0),
            (0.0, 0.8, 0.0),
        ],
    );
    p.set(
        &moans,
        json!({"loop": true, "loop_start": 1, "loop_end": 8}),
    );
    p.wire(&pain, &moans, port::M1, By::Add, 0.08);
    let voice = p.add(
        "va_oscillator",
        "Voice",
        json!({
            "saw": 0.9, "pulse": 0.3, "pulse_width": 0.25, "drift": 0.8, "velocity": 0,
            "detune_semi": 3,
        }),
    );
    p.wire(&pain, &voice, port::DETUNE, By::Add, 1.6);
    p.wire(&moans, &voice, port::DETUNE, By::Add, 4.0);
    let moan = p.add(
        "formant",
        "Moan",
        json!({
            "vowel": 3.8, "voice": 0.35, "breath": 0.4, "resonance": 1.3, "variation": 0.6,
        }),
    );
    p.pair(&voice, &moan, 0.6);
    p.wire(&moans, &moan, port::M1, By::Add, -0.35);
    p.wire(&moans, &moan, port::GAIN, By::Times, 0.5);
    p.turn(2, &moan, port::GAIN, By::Swing, 2.0);
    p.start(2, 0.4);
    p.out(&moan, 0.6);
    p.add(
        "space",
        "",
        json!({"style": "Chamber", "decay": 1.6, "high_decay": 0.35, "mix": 0.22}),
    );
}

fn summon_demon(p: &mut Patch) {
    p.level(0.58);
    p.voices(1);
    velocity_is_level(p);
    lasts(p, 6.5);
    let air = air(p);
    let opens = course(
        p,
        "Opens",
        &[
            (0.0, 0.95, 0.0),
            (1.0, 0.8, -1.0),
            (0.5, 0.25, 0.0),
            (0.0, 0.9, 2.0),
        ],
    );
    let quake = p.add(
        "particles",
        "Quake",
        json!({
            "mode": "Burst", "density": 45, "cluster": 0.2, "pitch": 62, "spread": 1.2,
            "ring": 200, "tone": 0.35, "range": 0.15, "wash": 0.5, "build": 0.6, "time": 2,
            "width": 0.6,
        }),
    );
    let grows = course(
        p,
        "Grows",
        &[
            (0.15, 0.1, 0.0),
            (1.0, 1.7, -1.0),
            (0.4, 1.0, 0.0),
            (0.0, 2.0, 0.0),
        ],
    );
    p.wire(&grows, &quake, port::GAIN, By::Times, 1.0);
    p.turn(2, &quake, port::GAIN, By::Swing, 0.8);
    p.out(&quake, 1.35);

    // Stones that jump, and then the rock itself, torn like cloth.
    let rift = p.add(
        "particles",
        "Rift",
        json!({
            "mode": "Burst", "density": 55, "cluster": 0.35, "pitch": 480, "spread": 3,
            "ring": 11, "tone": 0.3, "range": 0.8, "bounce": 0.4, "wash": 0.5, "build": 1,
            "delay": 0.8, "time": 1.75, "width": 1, "gain": 0.35,
        }),
    );
    p.wire(&opens, &rift, port::M1, By::Add, 0.36);
    p.wire(&opens, &rift, port::M2, By::Add, 0.17);
    p.wire(&opens, &rift, port::M3, By::Add, -0.2);

    let burst = course(
        p,
        "Bursts",
        &[(0.0, 1.78, 0.0), (1.0, 0.004, 0.0), (0.0, 0.8, 4.0)],
    );
    let push = p.add(
        "zdf_filter",
        "Push",
        json!({"model": "Clean 24 dB", "cutoff": 65}),
    );
    p.pair(&air, &push, 2.0);
    p.wire(&burst, &push, port::CUTOFF, By::Add, 0.3);
    p.wire(&burst, &push, port::GAIN, By::Times, 1.0);
    let tear = rounded(p, &[(&rift, 1.3), (&push, 0.7)], 0.3, 0.95);
    p.turn(2, &tear, port::GAIN, By::Swing, 4.0);
    p.turn(2, &rift, port::M1, By::Add, 0.2);

    // The throat: it draws up, roars, and ends in a rumble.
    let roar = course(
        p,
        "Growl",
        &[
            (0.0, 1.8, 0.0),
            (0.85, 0.2, 0.0),
            (0.45, 0.3, 0.0),
            (1.0, 0.45, 0.0),
            (0.8, 0.7, 0.0),
            (0.35, 0.5, 0.0),
            (0.45, 0.25, 0.0),
            (0.0, 1.0, 1.0),
        ],
    );
    let gurgle = wander(p, "Gurgle", 19.0, "Random steps");
    let cords = p.add(
        "va_oscillator",
        "Cords",
        json!({
            "saw": 1, "pulse": 0.4, "pulse_width": 0.15, "sub": 0.7, "drift": 1,
            "velocity": 0, "fm": 0.12, "gain": 0.6,
        }),
    );
    p.wire(&air, &cords, port::IN, By::Add, 0.7);
    p.wire(&roar, &cords, port::DETUNE, By::Add, 11.0);
    p.wire(&gurgle, &cords, port::DETUNE, By::Add, 1.3);
    p.wire(&gurgle, &cords, port::GAIN, By::Swing, 0.8);
    let throat = p.add(
        "formant",
        "Throat",
        json!({
            "vowel": 3.7, "voice": 0, "shift": -6, "resonance": 0.9, "breath": 0.25,
            "gain": 0.6,
            "variation": 0.5, "width": 0.7,
        }),
    );
    p.pair(&cords, &throat, 1.2);
    // The folds above them flap at a pace of their own, which makes it a growl.
    let folds = p.add(
        "va_oscillator",
        "False cords",
        json!({
            "saw": 0.8, "triangle": 0.4, "detune_oct": -1, "detune_semi": -4, "drift": 1,
            "velocity": 0,
        }),
    );
    p.wire(&gurgle, &folds, port::DETUNE, By::Add, 4.0);
    p.wire(&roar, &folds, port::DETUNE, By::Add, 9.0);

    p.wire(&roar, &throat, port::M1, By::Add, -0.45);
    let gape = p.add(
        "shaper",
        "Gape",
        json!({"drive": 0.45, "tone": 6000, "gain": 0.8}),
    );
    p.pair(&throat, &gape, 1.0);
    p.wire(&roar, &gape, port::GAIN, By::Times, 1.0);
    p.wire(&folds, &gape, port::GAIN, By::Swing, 1.4);
    p.turn(1, &gape, port::M1, By::Add, 0.45);
    p.turn(1, &throat, port::M3, By::Add, 0.2);
    p.out(&gape, 1.9);
    softer(p, &gape, port::M3, -0.25);
    softer(p, &throat, port::M1, 0.12);
    let pitch = p.pitch();
    p.turn_bent(0, &pitch, port::DETUNE, By::Add, 10.0, bend::INVERT);
    p.turn_bent(0, &throat, port::M2, By::Add, 0.35, bend::INVERT);
    p.start(0, 0.7);
    p.start(1, 0.4);
    p.start(2, 0.5);
    p.add(
        "space",
        "",
        json!({
            "style": "Vast", "decay": 3.2, "high_decay": 0.3, "low_decay": 1.2, "mix": 0.2,
        }),
    );
}
