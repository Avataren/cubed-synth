//! The ghost, the risen dead and those who pray to them.

use serde_json::json;

use super::super::{luck, rounded, softer, velocity_is_level};
use super::{air, course, lasts, wander, whisper};
use crate::patch::{bend, port, By, Node, Patch};

pub fn ghost_wail(p: &mut Patch) {
    p.level(0.8);
    p.voices(2);
    velocity_is_level(p);
    lasts(p, 5.5);
    // No two cries rise as far, last as long or start from the same note.
    let lucks = ["Reach", "Length"]
        .map(|name| p.add("performance", name, json!({"depth": 0, "drift_amount": 0})));
    let random = |p: &mut Patch, i: usize, to: &Node, input, amount| {
        let from = (&lucks[i], port::OUT2);
        p.connect(from, (to, input), By::Add, amount, bend::NONE);
    };
    // Up, over the edge where the voice breaks, and down.
    let cry = course(
        p,
        "Cry",
        &[
            (-0.6, 0.0005, 0.0),
            (0.4, 0.55, 1.0),
            (0.5, 0.4, 0.0),
            (0.9, 0.05, 0.0),
            (0.45, 0.2, 0.0),
            (0.25, 0.5, 0.0),
            (-1.0, 1.5, -0.5),
        ],
    );
    let level = course(
        p,
        "Level",
        &[
            (0.75, 0.45, 0.0),
            (1.0, 0.6, 0.0),
            (0.7, 0.6, 0.0),
            (0.0, 1.6, 1.0),
        ],
    );
    let mouth = course(
        p,
        "Mouth",
        &[
            (-1.0, 0.0005, 0.0),
            (0.6, 0.95, 0.0),
            (0.1, 0.6, 0.0),
            (-1.0, 1.4, 0.0),
        ],
    );
    for node in [&cry, &level, &mouth] {
        random(p, 1, node, port::M1, 0.08);
    }
    p.set(&cry, json!({"gain": 0.75}));
    random(p, 0, &cry, port::GAIN, 0.25);
    let pitch = p.pitch();
    random(p, 1, &pitch, port::DETUNE, 3.0);
    let shiver = p.add(
        "performance",
        "Shiver",
        json!({
            "rate": 5.4, "delay": 0.35, "fade": 0.6, "human": 1, "depth": 0.7,
            "drift_rate": 1.2,
        }),
    );
    p.turn(1, &shiver, port::M1, By::Add, 0.5);
    let throat = p.add(
        "formant",
        "Hollow",
        json!({
            "vowel": 2.1, "voice": 0.75, "breath": 0.45, "resonance": 1.3, "width": 0.8,
            "variation": 1,
        }),
    );
    p.wire(&mouth, &throat, port::M1, By::Add, -0.38);
    random(p, 0, &throat, port::M1, 0.12);
    p.wire(&level, &throat, port::GAIN, By::Times, 1.0);
    p.out(&throat, 1.35);
    softer(p, &throat, port::M1, 0.12);
    p.turn_bent(1, &throat, port::M1, By::Add, 0.2, bend::INVERT);
    // Its shadow is a little sharp, falls further and is heard on the other side.
    for (name, cents, falls, shakes, frets, left, right) in [
        ("Spirit", 0.0, 12.0, 1.1, 1.0, 0.8, 0.5),
        ("Its shadow", 45.0, 15.0, -1.3, 2.6, 0.15, 0.5),
    ] {
        let voice = p.add(
            "va_oscillator",
            name,
            json!({
                "saw": 0.5, "triangle": 0.7, "pulse": 0.2, "pulse_width": 0.2, "drift": 1,
                "velocity": 0, "detune_cents": cents,
            }),
        );
        p.wire(&cry, &voice, port::DETUNE, By::Add, falls);
        p.wire(&shiver, &voice, port::DETUNE, By::Add, shakes);
        p.turn(1, &voice, port::DETUNE, By::Add, frets);
        let drift = (&shiver, port::OUT4);
        let input = (&voice, port::DETUNE);
        p.connect(drift, input, By::Add, 1.2 * shakes, bend::NONE);
        p.wire(&voice, &throat, port::IN, By::Add, left);
        p.wire(&voice, &throat, port::IN2, By::Add, right);
    }
    // At the ear.
    let air = air(p);
    let close = p.add(
        "formant",
        "At the ear",
        json!({"vowel": 3, "voice": 1, "shift": 2, "resonance": 0.9, "width": 1}),
    );
    p.pair(&air, &close, 1.0);
    p.wire(&mouth, &close, port::M1, By::Add, -0.45);
    p.wire(&level, &close, port::GAIN, By::Times, 1.0);
    softer(p, &close, port::GAIN, -0.2);
    p.out(&close, 0.55);
    p.turn(0, &pitch, port::DETUNE, By::Add, 14.0);
    p.set(&throat, json!({"gain": 0.44}));
    p.turn_bent(1, &throat, port::GAIN, By::Add, 0.1, bend::INVERT);
    p.turn_bent(0, &throat, port::GAIN, By::Add, 0.31, bend::INVERT);
    p.start(0, 0.3);
    p.start(1, 0.4);
    p.add(
        "space",
        "",
        json!({
            "style": "Vast", "decay": 4.5, "predelay": 60, "shimmer": 0.15,
            "high_decay": 0.4, "low_cut": 200, "mix": 0.35,
        }),
    );
}

pub fn raise_dead(p: &mut Patch) {
    p.level(0.71);
    p.voices(2);
    velocity_is_level(p);
    lasts(p, 6.0);
    let air = air(p);
    let grave = course(
        p,
        "Grave",
        &[
            (0.2, 0.05, 0.0),
            (1.0, 0.7, 0.0),
            (0.5, 0.5, 0.0),
            (0.0, 1.0, 0.0),
        ],
    );
    let earth = p.add(
        "particles",
        "Earth",
        json!({
            "mode": "Burst", "density": 130, "cluster": 0.7, "pitch": 260, "spread": 3,
            "ring": 14, "tone": 0.15, "range": 0.8, "wash": 0.35, "build": 0.4, "time": 2.2,
            "width": 0.8,
        }),
    );
    p.wire(&grave, &earth, port::GAIN, By::Times, 1.0);
    p.out(&earth, 1.0);
    let heave = p.add(
        "zdf_filter",
        "Heave",
        json!({"model": "Clean 24 dB", "cutoff": 60, "resonance": 0.3}),
    );
    p.pair(&air, &heave, 2.0);
    p.wire(&grave, &heave, port::CUTOFF, By::Add, 0.12);
    p.wire(&grave, &heave, port::GAIN, By::Times, 1.0);
    p.out(&heave, 0.5);
    // Loose bones.
    let bones = p.add(
        "particles",
        "Bones",
        json!({
            "mode": "Burst", "density": 75, "cluster": 0.6, "pitch": 1050, "spread": 1.7,
            "ring": 14, "tone": 0.92, "range": 0.7, "bounce": 0.6, "delay": 0.4,
            "build": 0.6, "time": 2.2, "width": 1,
        }),
    );
    p.set(&bones, json!({"density": 45, "gain": 0.45}));
    p.turn(0, &bones, port::M1, By::Add, 0.12);
    p.turn(0, &bones, port::GAIN, By::Add, 0.25);

    // And one after the other into their places, the last one home.
    let knocks = course(
        p,
        "Into place",
        &[
            (0.35, 0.8, 0.0),
            (0.5, 0.36, 0.0),
            (0.4, 0.27, 0.0),
            (0.6, 0.2, 0.0),
            (0.5, 0.14, 0.0),
            (0.7, 0.1, 0.0),
            (1.0, 0.15, 0.0),
            (0.0, 0.2, 0.0),
        ],
    );
    let luck = luck(p);
    let pace = (&luck, port::OUT2);
    p.connect(pace, (&knocks, port::M1), By::Add, 0.05, bend::NONE);
    let which = wander(p, "Which", 17.0, "Random steps");
    let each = p.add("combine", "Each bone", json!({"op": "Sample and hold"}));
    p.wire(&which, &each, port::IN, By::Add, 1.0);
    let tap = p.add("combine", "Tap", json!({}));
    p.wire(&knocks, &tap, port::IN, By::Add, 1.0);
    for node in [&each, &tap] {
        p.connect(
            (&knocks, port::OUT2),
            (node, port::IN2),
            By::Add,
            1.0,
            bend::NONE,
        );
    }
    let bone = p.add(
        "modal",
        "Long bone",
        json!({
            "model": "Xylophone", "material": "Wood", "strike": 0, "decay": 0.4,
            "variation": 1, "brightness": 0.5,
        }),
    );
    p.wire(&tap, &bone, port::IN, By::Add, 1.0);
    p.wire(&bones, &bone, port::IN, By::Add, 0.3);
    p.wire(&each, &bone, port::DETUNE, By::Add, 9.0);
    p.turn(0, &bone, port::GAIN, By::Add, 0.25);
    p.set(&bone, json!({"gain": 0.6}));
    rounded(p, &[(&bones, 1.0), (&bone, 1.1)], 0.3, 1.45);

    // It draws breath, over cords as dry as the rest.
    let draws = course(
        p,
        "Breath",
        &[
            (0.0, 1.9, 0.0),
            (1.0, 0.85, -1.0),
            (0.1, 0.15, 0.0),
            (0.7, 0.35, 0.0),
            (0.0, 1.1, 1.0),
        ],
    );
    let cords = p.add(
        "va_oscillator",
        "Dry cords",
        json!({
            "saw": 0, "pulse": 1, "pulse_width": 0.08, "detune_oct": -3, "drift": 1,
            "velocity": 0,
        }),
    );
    p.wire(&which, &cords, port::DETUNE, By::Add, 5.0);
    p.wire(&draws, &cords, port::DETUNE, By::Add, 7.0);
    let chest = p.add(
        "formant",
        "Chest",
        json!({
            "vowel": 3.6, "voice": 0.1, "shift": -3, "resonance": 1.5, "width": 0.7,
        }),
    );
    p.pair(&cords, &chest, 1.0);
    p.pair(&air, &chest, 0.4);
    p.wire(&draws, &chest, port::M1, By::Add, -0.5);
    p.wire(&draws, &chest, port::GAIN, By::Times, 0.42);
    // Few and far pulses in a big chest are the louder ones.
    p.set(&chest, json!({"gain": 0.75}));
    p.turn_bent(1, &chest, port::GAIN, By::Add, 0.25, bend::INVERT);
    p.turn(2, &chest, port::GAIN, By::Swing, 1.7);
    p.out(&chest, 1.0);
    let pitch = p.pitch();
    p.turn_bent(1, &pitch, port::DETUNE, By::Add, 12.0, bend::INVERT);
    p.turn_bent(1, &bones, port::M2, By::Add, 0.12, bend::INVERT);
    p.turn_bent(1, &earth, port::M2, By::Add, 0.12, bend::INVERT);
    p.start(0, 0.5);
    p.start(1, 0.6);
    p.start(2, 0.5);
    p.add(
        "space",
        "",
        json!({"style": "Chamber", "decay": 1.4, "high_decay": 0.35, "mix": 0.18}),
    );
}

pub fn dark_ritual(p: &mut Patch) {
    p.level(0.78);
    p.voices(1);
    velocity_is_level(p);
    p.amp(json!({"attack": 0.8, "decay": 0, "sustain": 1, "release": 1.2}));
    let air = air(p);
    // Two old men on nearly one note: they say it together, and each runs out of
    // breath in his own time.
    let throat = p.add(
        "formant",
        "Throats",
        json!({
            "vowel": 3.2, "voice": 0.05, "shift": -2, "resonance": 1.3, "breath": 0.15,
            "variation": 1, "width": 0.7,
        }),
    );
    let word = p.add(
        "stages",
        "Words",
        json!({
            "mode": "Steps", "order": "Random", "count": 8, "rate": 2.3, "glide": 0.45,
            "level1": 0.9, "level2": 0.2, "level3": -0.5, "level4": 0.6, "level5": -0.9,
            "level6": 0, "level7": -0.2, "level8": 0.4,
        }),
    );
    let hurry = wander(p, "Hurry", 0.6, "Random curve");
    p.wire(&hurry, &word, port::M2, By::Add, 0.07);
    p.wire(&word, &throat, port::M1, By::Add, -0.27);
    p.wire(&word, &throat, port::GAIN, By::Swing, 0.65);
    p.turn(0, &throat, port::M3, By::Add, 0.2);
    p.turn(0, &throat, port::GAIN, By::Swing, 0.6);
    p.set(&throat, json!({"gain": 0.7}));
    softer(p, &throat, port::M1, 0.2);
    softer(p, &throat, port::M3, -0.15);
    for (name, cents, bends, [holds, out, rests, holds2, rests2], left, right) in [
        ("Elder", -10.0, 1.1, [3.4, 0.5, 0.9, 2.2, 1.2], 0.6, 0.3),
        ("Other", 14.0, -1.7, [4.3, 0.7, 1.9, 2.4, 1.5], 0.25, 0.6),
    ] {
        let lungs = course(
            p,
            "Lungs",
            &[
                (1.0, 0.35, 0.0),
                (0.7, holds, 0.0),
                (0.0, out, 0.0),
                (0.0, rests, 0.0),
                (0.9, 0.45, 0.0),
                (0.6, holds2, 0.0),
                (0.0, out, 0.0),
                (0.0, rests2, 0.0),
            ],
        );
        p.set(
            &lungs,
            json!({"loop": true, "loop_start": 1, "loop_end": 8}),
        );
        p.wire(&hurry, &lungs, port::M1, By::Add, -0.05);
        let cords = p.add(
            "va_oscillator",
            name,
            json!({
                "saw": 1, "pulse": 0.5, "pulse_width": 0.12, "sub": 0.7, "drift": 0.8,
                "detune_cents": cents, "velocity": 0,
            }),
        );
        p.wire(&lungs, &cords, port::GAIN, By::Times, 1.0);
        p.wire(&lungs, &cords, port::DETUNE, By::Add, 3.0);
        p.wire(&word, &cords, port::DETUNE, By::Add, bends);
        // Between two lines he draws breath.
        let inhales = p.add("combine", "Inhales", json!({}));
        p.wire(&air, &inhales, port::IN, By::Add, 0.35);
        let empty = (&lungs, port::OUT);
        p.connect(empty, (&inhales, port::IN2), By::Add, 1.0, bend::INVERT);
        for from in [&cords, &inhales] {
            p.wire(from, &throat, port::IN, By::Add, left);
            p.wire(from, &throat, port::IN2, By::Add, right);
        }
    }
    p.out(&throat, 1.0);
    let ([mouth, teeth], _) = whisper(
        p,
        &air,
        6.5,
        json!({"vowel": 3.6, "voice": 0.5, "variation": 1, "resonance": 1.1, "width": 1}),
    );
    // Now and then.
    let when = wander(p, "When", 0.9, "Random curve");
    let now = p.add(
        "combine",
        "Now",
        json!({"op": "Compare", "b_amount": 0.2, "rise": 0.2, "fall": 0.35}),
    );
    p.wire(&when, &now, port::IN, By::Add, 1.0);
    for (node, level) in [(&mouth, 0.9), (&teeth, 0.25)] {
        p.wire(&now, node, port::GAIN, By::Times, 0.5);
        p.turn(1, node, port::GAIN, By::Swing, 2.0);
        p.out(node, level);
    }
    // Something heavy is dragged, by fits and starts.

    let pull = p.add(
        "combine",
        "Pull",
        json!({"op": "Compare", "b_amount": 0.4, "rise": 0.2, "fall": 0.1}),
    );
    p.connect(
        (&when, port::OUT4),
        (&pull, port::IN),
        By::Add,
        1.0,
        bend::NONE,
    );
    let stick = wander(p, "Stick and slip", 9.0, "Random steps");
    let slab = p.add(
        "particles",
        "Slab",
        json!({
            "density": 110, "cluster": 0.5, "pitch": 420, "spread": 2.6, "ring": 26,
            "tone": 0.45, "range": 0.6, "wash": 0.25, "glide": 0.15, "width": 0.7,
        }),
    );
    p.wire(&stick, &slab, port::M1, By::Add, 0.16);
    p.wire(&stick, &slab, port::M2, By::Add, 0.05);
    p.wire(&pull, &slab, port::GAIN, By::Times, 1.0);
    p.turn(2, &pull, port::IN, By::Add, 0.9);
    p.turn(2, &slab, port::GAIN, By::Swing, 0.8);
    p.out(&slab, 0.42);
    p.start(0, 0.4);
    p.start(1, 0.4);
    p.start(2, 0.4);
    p.add(
        "space",
        "",
        json!({"style": "Vast", "decay": 4, "high_decay": 0.35, "mix": 0.28}),
    );
}
