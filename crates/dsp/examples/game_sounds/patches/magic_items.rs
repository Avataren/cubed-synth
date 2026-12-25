//! Enchanted things and small signs.

use serde_json::{json, Value};

use super::{luck, size, softer, Maker};
use crate::patch::{bend, port, By, Node, Patch};

pub const SOUNDS: &[Maker] = &[
    ("enchant", enchant),
    ("rune_activate", rune_activate),
    ("magic_pickup", magic_pickup),
    ("potion", potion),
    ("level_up", level_up),
    ("secret_found", secret_found),
    ("wand_flick", wand_flick),
];

/// The pushes of a mallet for a body to be struck with: each `(at, force)` in seconds
/// after the note began, 1 a full hit; `contact` is how long the two touch. Two of
/// them, or three if the first comes at once.
fn mallet(p: &mut Patch, name: &str, contact: f64, hits: &[(f64, f64)]) -> Node {
    // A stage lasts half a millisecond at least: what touches for less is a spike
    // with bent sides. `area` is what is under one side, of the straight one's twice.
    let half = (0.5 * contact).max(0.0005);
    let area = (0.25 * contact / half).min(0.5);
    let under = |bent: f64| 1.0 / bent - 1.0 / (bent.exp() - 1.0);
    let bent = (1..=100).map(|i| 0.1 * i as f64);
    let bent = bent.clone().find(|b| under(*b) <= area).unwrap_or(10.0);
    let mut points = Vec::new();
    let mut now = 0.0;
    for (at, force) in hits {
        if *at > now {
            points.push((0.0, at - now, 0.0));
        }
        points.extend([(0.5 * force, half, -bent), (0.0, half, bent)]);
        now = at + 2.0 * half;
    }
    let push = course(p, name, 1.0, &points);
    // A body takes a sound, not a control signal.
    let heard = p.add("combine", name, json!({}));
    let height = 0.0001 / (half * under(bent));
    p.wire(&push, &heard, port::IN, By::Add, 2.0 * height as f32);
    heard
}

/// What an envelope goes to at its end: not heard, but not nothing. With nothing left
/// to come a voice whose tones never end by themselves is cut off there and then.
const GONE: f64 = 0.0001;

/// Levels one after the other, each with the seconds it takes to get there and the
/// curve of the way: it plays through, however short the note.
fn course(p: &mut Patch, name: &str, velocity: f64, points: &[(f64, f64, f64)]) -> Node {
    let mut settings = json!({"count": points.len(), "sustain": 0, "velocity": velocity});
    for (i, (level, time, curve)) in points.iter().enumerate() {
        let k = i + 1;
        settings[format!("level{k}")] = json!(level);
        settings[format!("time{k}")] = json!(time.max(0.0005));
        settings[format!("curve{k}")] = json!(curve);
    }
    p.add("stages", name, settings)
}

/// The semitones a level of 1 stands for.
const TUNE: f32 = 24.0;

/// Pitches in semitones over the note, each from its own second on: four at most.
fn tune(p: &mut Patch, name: &str, notes: &[(f64, f64)]) -> Node {
    let mut points = Vec::new();
    for (i, (_, up)) in notes.iter().enumerate() {
        // There a moment before the blow; the last one stays.
        let from = if i == 0 { 0.0 } else { notes[i].0 - 0.001 };
        let to = notes.get(i + 1).map_or(from + 0.01, |next| next.0 - 0.001);
        let level = up / TUNE as f64;
        points.extend([(level, 0.0, 0.0), (level, to - from - 0.0005, 0.0)]);
    }
    let tune = course(p, name, 0.0, &points);
    // Else it would go back to the note at the end.
    p.set(&tune, json!({"on_release": "Play on"}));
    tune
}

/// Partials that sound for as long as something lets them.
fn tones(p: &mut Patch, name: &str, partials: u32, tilt: f64, more: Value) -> Node {
    let all = json!({"mode": "Spectrum", "partials": partials, "tilt": tilt, "gated": false});
    let node = p.add("harmonic", name, all);
    p.set(&node, more);
    node
}

/// The lower `from` is, the duller are the tones.
fn duller(p: &mut Patch, from: &Node, to: &Node, by: f32) {
    let to = (to, port::M1);
    p.connect((from, port::OUT), to, By::Add, by, bend::INVERT);
}

/// No two are quite in the same tune.
fn stray(p: &mut Patch, luck: &Node, to: &Node, semitones: f32) {
    let to = (to, port::DETUNE);
    p.connect((luck, port::OUT2), to, By::Add, semitones, bend::NONE);
}

fn enchant(p: &mut Patch) {
    p.level(1.2);
    // Four runes burn in, each sooner than the last.
    const LOCK: f64 = 1.2;
    let mut runes = Vec::new();
    for (heat, left, wait, curve) in [
        (0.75, 0.03, 0.37, 5.0),
        (0.8, 0.04, 0.28, 5.0),
        (0.9, 0.05, 0.21, 4.0),
        (1.0, 0.0, 0.32, 4.0),
    ] {
        runes.extend([(heat, 0.006, 0.0), (left, wait, curve)]);
    }
    let burn = course(p, "Runes", 1.0, &runes);
    let sizzle = p.add(
        "particles",
        "Sizzle",
        json!({
            "mode": "Burst", "density": 1100, "cluster": 0.65, "pitch": 2500, "spread": 1.9,
            "ring": 2.2, "tone": 0.25, "range": 0.85, "time": 2.4, "width": 0.8,
            "gain": 0.45,
        }),
    );
    p.wire(&burn, &sizzle, port::GAIN, By::Times, 1.0);
    p.turn(1, &sizzle, port::GAIN, By::Add, 0.35);
    p.turn(1, &sizzle, port::M1, By::Add, 0.06);
    p.start(1, 0.4);
    p.out(&sizzle, 0.75);
    // Every burn wakes the metal, and then it sings by itself, as if bowed.
    let breath = p.add(
        "noise",
        "Bow",
        json!({"noiseType": "White", "is_enabled": true, "gain": 0.6, "quality": "Clean"}),
    );
    let bow = course(
        p,
        "Stroke",
        1.0,
        &[(0.1, 0.3, 0.0), (1.0, LOCK - 0.32, -2.5), (0.0, 0.06, 0.0)],
    );
    p.wire(&bow, &breath, port::GAIN, By::Times, 1.0);
    // Its pitch is drawn up into place.
    let draw = course(
        p,
        "Drawn up",
        0.0,
        &[(-1.0, 0.0005, 0.0), (0.0, LOCK, -1.0), (GONE, 2.6, 0.0)],
    );
    let lock = mallet(p, "Lock", 0.0004, &[(LOCK, 1.5)]);
    let clack = p.add(
        "modal",
        "Clack",
        json!({
            "model": "Plate", "material": "Metal", "strike": 0, "decay": 0.05,
            "brightness": 0.45, "detune_oct": -2, "width": 0.4, "gain": 0.45,
        }),
    );
    let blades = [("Blade", 0, 0, 0.42, 3.1), ("Edge", 0, 7, 0.3, 4.3)];
    for (name, oct, semi, level, beat) in blades {
        let blade = p.add(
            "modal",
            name,
            json!({
                "model": "Bar", "material": "Metal", "strike": 0, "decay": 0.35,
                "damping": 0.75, "beat": beat, "brightness": 0.33, "detune_oct": oct,
                "detune_semi": semi, "width": 0.8,
            }),
        );
        p.wire(&breath, &blade, port::IN, By::Add, 0.1);
        p.wire(&sizzle, &blade, port::IN, By::Add, 0.12);
        p.wire(&lock, &blade, port::IN, By::Add, 0.4);
        p.wire(&draw, &blade, port::DETUNE, By::Add, 2.0);
        p.wire(&bow, &blade, port::M4, By::Add, 0.12);
        softer(p, &blade, port::M4, -0.3);
        p.out(&blade, level);
    }
    // It locks: a clack with some weight, and a bright ring over what still sings.
    p.wire(&lock, &clack, port::IN, By::Add, 1.0);
    p.turn(0, &clack, port::GAIN, By::Add, 0.4);
    p.turn(0, &breath, port::GAIN, By::Add, 0.4);
    p.out(&clack, 0.65);
    let ring = p.add(
        "modal",
        "Ring",
        json!({
            "model": "Hand bell", "strike": 0, "decay": 0.45, "beat": 2.6,
            "brightness": 0.45, "detune_oct": 1, "width": 0.8,
        }),
    );
    p.wire(&lock, &ring, port::IN, By::Add, 1.0);
    softer(p, &ring, port::M4, -0.3);
    p.out(&ring, 0.36);
    p.start(0, 0.5);
    size(p, 2, 12.0);
    let space = json!({
        "style": "Plate", "decay": 1.8, "high_decay": 0.35, "high_cut": 7000,
        "mix": 0.18,
    });
    p.add("space", "", space);
}

fn rune_activate(p: &mut Patch) {
    let luck = luck(p);
    // The carved stone gives under a finger, and falls into place.
    let stone = p.add(
        "modal",
        "Stone",
        json!({
            "model": "Plate", "material": "Stone", "hardness": 0.6, "position": 0.4,
            "decay": 0.7, "brightness": 0.45, "noise": 0.4, "variation": 1,
            "detune_oct": 2, "detune_semi": 2, "width": 0.7,
        }),
    );
    let place = mallet(p, "Falls into place", 0.0008, &[(0.12, 1.8)]);
    p.wire(&place, &stone, port::IN, By::Add, 1.0);
    stray(p, &luck, &stone, 1.2);
    p.out(&stone, 0.62);
    let dust = p.add(
        "particles",
        "Dust",
        json!({
            "mode": "Burst", "density": 110, "cluster": 0.6, "pitch": 1300, "spread": 2.5,
            "ring": 4, "tone": 0.35, "range": 0.85, "bounce": 0.35, "delay": 0.12,
            "time": 0.8, "gain": 0.3,
        }),
    );
    p.out(&dust, 0.6);
    // The hum comes up out of the rock, which goes on answering it.
    let rise = [
        (0.0, 0.12, 0.0),
        (0.25, 0.12, 0.0),
        (1.0, 0.5, -1.5),
        (0.6, 0.6, 0.0),
        (GONE, 1.3, 2.0),
    ];
    let rise = course(p, "Rise", 1.0, &rise);
    let from = course(
        p,
        "From below",
        0.0,
        &[(-1.0, 0.0005, 0.0), (-0.85, 0.12, 0.0), (0.0, 0.55, 1.5)],
    );
    let hum =
        json!({"odd_even": 0.25, "shimmer": 0.75, "shimmer_rate": 3, "width": 0.7, "gain": 0.6});
    let hum = tones(p, "Hum", 32, 3.0, hum);
    p.wire(&from, &hum, port::DETUNE, By::Add, 9.0);
    p.wire(&rise, &hum, port::GAIN, By::Times, 1.0);
    duller(p, &rise, &hum, 0.3);
    softer(p, &hum, port::M1, 0.2);
    p.turn(0, &hum, port::GAIN, By::Add, 0.4);
    p.wire(&hum, &stone, port::IN, By::Add, 0.05);
    p.out(&hum, 0.32);
    // A mouth in it opens, and lets one overtone through after the other.
    let glow = [
        (0.0, 0.35, 0.0),
        (1.0, 0.75, -0.5),
        (0.6, 0.5, 0.0),
        (0.0, 1.1, 1.5),
    ];
    let glow = course(p, "Glow", 1.0, &glow);
    let mouth = p.add(
        "formant",
        "Mouth",
        json!({"model": "Vowel", "vowel": 3.6, "voice": 0.3, "resonance": 4, "gain": 0.3}),
    );
    p.pair(&hum, &mouth, 1.0);
    p.wire(&glow, &mouth, port::M1, By::Add, -0.75);
    p.turn(2, &mouth, port::GAIN, By::Add, 0.27);
    p.wire(&glow, &mouth, port::GAIN, By::Times, 1.0);
    p.out(&mouth, 0.7);
    p.start(0, 0.5);
    p.start(2, 0.5);
    size(p, 1, 12.0);
    let space = json!({
        "style": "Hall", "decay": 2.2, "high_decay": 0.35, "low_cut": 60,
        "high_cut": 6000, "mix": 0.2,
    });
    p.add("space", "", space);
}

fn magic_pickup(p: &mut Patch) {
    let luck = luck(p);
    // A tiny glass instrument in a wooden case: A, E, C sharp, and B left open.
    let case = p.add(
        "modal",
        "Case",
        json!({
            "model": "Wood block", "material": "Wood", "strike": 0, "decay": 0.8,
            "brightness": 0.3, "detune_semi": -10, "detune_oct": -1,
        }),
    );
    p.out(&case, 0.07);
    // Two glasses take turns, a third is there for what is rare.
    let glasses = [
        ("One", [(0.0, 0.6), (0.15, 0.5)], [0.0, 4.0], 1.27),
        ("Other", [(0.075, 0.55), (0.27, 1.4)], [7.0, 14.0], 1.27),
        ("Rare", [(0.4, 1.0), (0.53, 0.8)], [19.0, 16.0], 0.7),
    ];
    for (name, hits, up, level) in glasses {
        let push = mallet(p, name, 0.00025, &hits);
        p.wire(&push, &case, port::IN, By::Add, 1.0);
        let glass = p.add(
            "modal",
            name,
            json!({
                "model": "Glass", "strike": 0, "decay": 1.2, "brightness": 0.4,
                "beat": 2.3, "width": 0.7,
            }),
        );
        p.wire(&push, &glass, port::IN, By::Add, 1.0);
        let tune = tune(p, name, &[(0.0, up[0]), (hits[1].0, up[1])]);
        p.wire(&tune, &glass, port::DETUNE, By::Add, TUNE);
        stray(p, &luck, &glass, 0.12);
        softer(p, &glass, port::M4, -0.35);
        if name == "Rare" {
            p.set(&glass, json!({"gain": 0}));
            p.turn(0, &glass, port::GAIN, By::Add, 0.9);
        } else {
            // A mallet does less to a smaller glass.
            p.set(&glass, json!({"gain": 0.55}));
            p.turn(1, &glass, port::GAIN, By::Add, 0.45);
        }
        p.out(&glass, level);
    }
    // What it leaves in the hand: a little warmth on the note they come from.
    let warm = course(
        p,
        "Warm",
        1.0,
        &[(0.0, 0.2, 0.0), (1.0, 0.16, 0.0), (GONE, 1.9, 5.5)],
    );
    let glow = json!({"odd_even": -0.4, "shimmer": 0.8, "shimmer_rate": 6, "width": 0.9, "detune_oct": -1});
    let glow = tones(p, "Glow", 7, 7.0, glow);
    p.wire(&warm, &glow, port::GAIN, By::Times, 1.0);
    softer(p, &glow, port::M1, 0.3);
    p.out(&glow, 0.12);
    let motes = p.add(
        "particles",
        "Glints",
        json!({
            "mode": "Burst", "density": 16, "cluster": 0.1, "pitch": 3300, "spread": 0.9,
            "ring": 110, "tone": 1, "range": 0.6, "delay": 0.28, "time": 0.6, "width": 1,
            "gain": 0,
        }),
    );
    p.turn(0, &motes, port::GAIN, By::Add, 0.25);
    p.start(0, 0.3);
    p.out(&motes, 0.6);
    let pitch = p.pitch();
    p.turn(1, &pitch, port::DETUNE, By::Add, 12.0);
    let space = json!({"style": "Chamber", "decay": 1.1, "high_cut": 7000, "mix": 0.16});
    p.add("space", "", space);
}

fn potion(p: &mut Patch) {
    p.level(1.4);
    // Close by and dry: it is in the hand, then in the mouth, then in the body.
    let luck = luck(p);
    let cork = p.add(
        "percussion",
        "Cork",
        json!({
            "tone_type": "Two modes", "tone_freq": 610, "tone_ratio": 2.3, "tone_mix": 0.3,
            "tone_decay": 0.04, "sweep": -12, "sweep_time": 0.012, "click": 0.25,
            "click_color": 1800, "noise_level": 0.4, "noise_filter": "Band pass",
            "noise_color": 1300, "noise_res": 0.4, "noise_decay": 0.035, "variation": 0.4,
        }),
    );
    p.out(&cork, 0.5);
    // Three gulps: the throat opens and shuts, and each climbs as the air goes in.
    let (up, down, gap) = (0.04, 0.05, 0.1);
    let mut throat = vec![(0.0, 0.19, 0.0)];
    let mut swallow = vec![(-0.5, 0.0005, 0.0), (-0.5, 0.18, 0.0)];
    for (force, high, next) in [(0.8, 0.15, -0.42), (0.9, 0.25, -0.35), (1.0, 0.4, 0.0)] {
        throat.extend([(force, up, 1.0), (0.0, down + gap, 6.0)]);
        swallow.extend([(high, up + down, 1.0), (next, gap, 0.0)]);
    }
    let throat = course(p, "Throat", 1.0, &throat);
    let swallow = course(p, "Swallow", 0.0, &swallow);
    let gulp = json!({"odd_even": 0.5});
    let gulp = tones(p, "Gulp", 9, 11.0, gulp);
    p.wire(&swallow, &gulp, port::DETUNE, By::Add, 24.0);
    p.wire(&throat, &gulp, port::GAIN, By::Times, 1.0);
    duller(p, &throat, &gulp, 0.25);
    stray(p, &luck, &gulp, 1.0);
    p.out(&gulp, 0.55);
    // And then it is felt: warm, from below, and wide open.
    let warmth = [
        (0.0, 0.72, 0.0),
        (1.0, 0.4, -1.5),
        (0.45, 0.35, 1.0),
        (0.65, 0.2, 0.0),
        (GONE, 0.8, 2.0),
    ];
    let warmth = course(p, "Warmth", 1.0, &warmth);
    let climb = [
        (-1.0, 0.0005, 0.0),
        (-1.0, 0.7, 0.0),
        (0.08, 0.38, 2.0),
        (0.0, 0.5, 0.0),
    ];
    let climb = course(p, "Climb", 0.0, &climb);
    let body = p.add(
        "formant",
        "Body",
        json!({"model": "Vowel", "vowel": 4, "voice": 0.3, "resonance": 1.5}),
    );
    let chord = [
        ("Root", 0, 0, 14, 0.5, 0.0),
        ("Third", 1, 1, 8, 0.3, 3.0),
        ("Fifth", 1, 6, 8, 0.22, 1.0),
    ];
    for (name, oct, semi, partials, level, sweet) in chord {
        let tone = json!({"shimmer": 0.8, "shimmer_rate": 5, "width": 0.8, "detune_oct": oct, "detune_semi": semi});
        let tone = tones(p, name, partials, 8.0, tone);
        p.wire(&climb, &tone, port::DETUNE, By::Add, 5.0);
        // What is bad for one is a chord that has gone off.
        if sweet > 0.0 {
            p.turn(1, &tone, port::DETUNE, By::Add, sweet);
        }
        softer(p, &tone, port::M1, 0.2);
        p.pair(&tone, &body, level);
    }
    p.start(1, 1.0);
    p.wire(&warmth, &body, port::GAIN, By::Times, 1.0);
    p.wire(&warmth, &body, port::M1, By::Add, -0.45);
    p.turn(0, &body, port::GAIN, By::Add, 0.16);
    p.set(&body, json!({"gain": 0.3}));
    p.start(0, 0.5);
    p.out(&body, 0.8);
    // Bubbles, in the bottle and then in the blood.
    let bubbles = p.add(
        "particles",
        "Bubbles",
        json!({
            "mode": "Burst", "density": 48, "cluster": 0.4, "pitch": 900, "spread": 1.5,
            "ring": 36, "tone": 1, "glide": 0.9, "range": 0.65, "delay": 0.18, "time": 1.7,
            "width": 0.9, "gain": 0.3,
        }),
    );
    p.turn(0, &bubbles, port::GAIN, By::Add, 0.12);
    p.wire(&climb, &bubbles, port::M2, By::Add, 0.12);
    p.wire(&warmth, &bubbles, port::M1, By::Add, 0.13);
    p.wire(&warmth, &bubbles, port::M3, By::Add, 0.12);
    p.turn(1, &bubbles, port::M2, By::Add, 0.08);
    p.out(&bubbles, 0.7);
    p.turn_bent(2, &cork, port::M1, By::Add, 0.12, bend::INVERT);
    p.turn_bent(2, &gulp, port::DETUNE, By::Add, 9.0, bend::INVERT);
    p.turn_bent(2, &bubbles, port::M2, By::Add, 0.07, bend::INVERT);
    p.start(2, 0.5);
}

fn level_up(p: &mut Patch) {
    p.level(0.9);
    // B flat gathers, and opens into D: the bass climbs, the two notes in the middle
    // close in by a half step each, and light comes up over it.
    const TURN: f64 = 0.46;
    let turn = [
        (-1.0, 0.0005, 0.0),
        (-1.0, TURN - 0.03, 0.0),
        (0.0, 0.05, 0.0),
    ];
    let turn = course(p, "Turn", 0.0, &turn);
    let swell = [
        (0.24, 0.05, 0.0),
        (0.55, TURN - 0.05, -2.0),
        (1.0, 0.14, 1.0),
        (0.62, 0.6, 1.0),
        (GONE, 1.9, 2.5),
    ];
    let swell = course(p, "Swell", 1.0, &swell);
    let ground = json!({"shimmer": 0.4, "shimmer_rate": 3, "width": 0.7, "detune_oct": -2});
    let ground = tones(p, "Ground", 22, 3.6, ground);
    p.wire(&turn, &ground, port::DETUNE, By::Add, 4.0);
    let strings = json!({"shimmer": 0.7, "shimmer_rate": 6, "width": 1, "detune_semi": 7});
    let strings = tones(p, "Middle", 16, 6.0, strings);
    p.wire(&turn, &strings, port::DETUNE, By::Add, -1.0);
    let choir = p.add(
        "spectral_pad",
        "Choir",
        json!({"sound": "Choir aah", "velocity": 0, "detune_semi": 4, "motion": 0.5, "layers": 1}),
    );
    p.set(&choir, json!({"gain": 0.6}));
    p.wire(&turn, &choir, port::DETUNE, By::Add, 1.0);
    // The louder, the brighter: it opens from below.
    for (node, dark) in [(&ground, 0.3), (&strings, 0.35)] {
        duller(p, &swell, node, dark);
    }
    for (node, level) in [(&ground, 0.4), (&strings, 0.2), (&choir, 0.42)] {
        p.wire(&swell, node, port::GAIN, By::Times, 1.0);
        p.out(node, level);
    }
    // A drum before, and one that means it.
    let sticks = mallet(p, "Sticks", 0.0025, &[(TURN - 0.16, 0.45), (TURN, 1.5)]);
    let drum = p.add(
        "modal",
        "Drum",
        json!({
            "model": "Timpani", "strike": 0, "decay": 0.7, "brightness": 0.4,
            "detune_oct": -2, "width": 0.4, "gain": 0.35,
        }),
    );
    p.wire(&sticks, &drum, port::IN, By::Add, 1.0);
    p.turn(0, &drum, port::GAIN, By::Add, 0.6);
    p.set(&ground, json!({"gain": 0.6}));
    p.turn(0, &ground, port::GAIN, By::Add, 0.35);
    p.start(0, 0.5);
    p.out(&drum, 0.7);
    // The light: A, D, E and A, each over the last one's echo.
    let run = [(7.0, 0.05), (12.0, 0.15), (14.0, 0.25), (19.0, 0.38)];
    let bell = p.add(
        "modal",
        "Light",
        json!({
            "model": "Hand bell", "strike": 0, "decay": 0.42, "brightness": 0.4,
            "beat": 4.5, "detune_oct": 1, "width": 0.9, "gain": 0.3,
        }),
    );
    let tune = tune(p, "Tune", &run.map(|(up, at)| (TURN + at, up)));
    p.wire(&tune, &bell, port::DETUNE, By::Add, TUNE);
    for (two, force) in run.chunks(2).zip([0.9, 1.4]) {
        let hits = [(TURN + two[0].1, force), (TURN + two[1].1, 1.1 * force)];
        let push = mallet(p, "Light", 0.00025, &hits);
        p.wire(&push, &bell, port::IN, By::Add, 1.0);
    }
    p.turn(1, &bell, port::GAIN, By::Add, 0.6);
    softer(p, &bell, port::M4, -0.3);
    p.out(&bell, 0.55);
    p.turn(1, &strings, port::M3, By::Add, 0.3);
    p.start(1, 0.5);
    let space = json!({"style": "Hall", "decay": 2.2, "high_cut": 8000, "mix": 0.24});
    p.add("space", "", space);
}

fn secret_found(p: &mut Patch) {
    p.level(0.85);
    let luck = luck(p);
    // A minor comes down in soft steps; then the floor moves, and it is D flat major
    // that goes up. All the two have in common is the C, which was dark and is light.
    // When, how hard, and how far from A.
    let bars: [(&str, &[(f64, f64, f64)], f32); 3] = [
        (
            "One",
            &[(0.0, 0.7, 7.0), (0.34, 0.75, 0.0), (0.82, 0.75, -1.0)],
            0.42,
        ),
        ("Other", &[(0.17, 0.65, 3.0), (0.66, 0.9, -4.0)], 0.42),
        ("Third", &[(0.64, 1.1, -8.0), (1.0, 1.5, 15.0)], 0.42),
    ];
    for (name, notes, level) in bars {
        let hits: Vec<(f64, f64)> = notes.iter().map(|n| (n.0, n.1)).collect();
        let push = mallet(p, name, 0.0011, &hits);
        let bar = p.add(
            "modal",
            name,
            json!({
                "model": "Vibraphone", "strike": 0, "decay": 0.55, "brightness": 0.4,
                "beat": 2.2, "width": 0.7,
            }),
        );
        p.wire(&push, &bar, port::IN, By::Add, 1.0);
        let ups: Vec<(f64, f64)> = notes.iter().map(|n| (n.0, n.2)).collect();
        let tune = tune(p, name, &ups);
        p.wire(&tune, &bar, port::DETUNE, By::Add, TUNE);
        stray(p, &luck, &bar, 0.08);
        softer(p, &bar, port::M4, -0.45);
        p.out(&bar, level);
    }
    let open = [
        (0.0, 0.42, 0.0),
        (1.0, 0.5, -2.0),
        (0.6, 0.4, 0.0),
        (GONE, 2.2, 3.5),
    ];
    let open = course(p, "Opens", 1.0, &open);
    for (name, oct, semi, level) in [("Halo", -1, 4, 0.5), ("Halo above", 0, 3, 0.4)] {
        let halo = p.add(
            "spectral_pad",
            name,
            json!({
                "sound": "Halo", "velocity": 0, "detune_oct": oct, "detune_semi": semi,
                "motion": 0.7, "layers": 1,
            }),
        );
        p.set(&halo, json!({"gain": 0.3}));
        p.turn(0, &halo, port::GAIN, By::Add, 0.6);
        softer(p, &halo, port::GAIN, -0.25);
        p.wire(&open, &halo, port::GAIN, By::Times, 1.0);
        p.out(&halo, level);
    }
    let motes = p.add(
        "particles",
        "Shimmer",
        json!({
            "mode": "Burst", "density": 30, "cluster": 0.15, "pitch": 3000, "spread": 1.1,
            "ring": 160, "tone": 1, "range": 0.6, "delay": 0.66, "build": 0.5, "time": 1.3,
            "width": 1, "gain": 0,
        }),
    );
    p.turn(0, &motes, port::GAIN, By::Add, 0.3);
    softer(p, &motes, port::GAIN, -0.1);
    p.start(0, 0.5);
    p.out(&motes, 0.55);
    let pitch = p.pitch();
    p.turn(1, &pitch, port::DETUNE, By::Add, 12.0);
    let space = json!({
        "style": "Hall", "decay": 2.4, "shimmer": 0.25, "high_cut": 7000, "mix": 0.24,
    });
    p.add("space", "", space);
}

fn wand_flick(p: &mut Patch) {
    p.level(1.55);
    let luck = luck(p);
    // A thin stick through the air, no longer than a wrist takes to turn.
    let stick = p.add(
        "rotor",
        "Stick",
        json!({
            "speed": 0, "load": 1, "tone": 0, "jet": 1, "jet_hz": 3600, "whistle": 0.62,
            "boil": 0.15, "inertia": 0, "stop": 0.5, "width": 0.7,
        }),
    );
    let wrist = course(
        p,
        "Wrist",
        0.5,
        &[(1.0, 0.07, -0.5), (0.3, 0.05, 0.0), (0.0, 0.07, 1.0)],
    );
    p.wire(&wrist, &stick, port::M1, By::Add, 0.85);
    p.wire(&wrist, &stick, port::GAIN, By::Times, 1.0);
    p.connect(
        (&luck, port::OUT2),
        (&stick, port::M1),
        By::Swing,
        0.08,
        bend::NONE,
    );
    p.turn(0, &stick, port::M1, By::Add, 0.1);
    p.out(&stick, 1.5);
    // It stops short: wood, and a note as small as a drop, from five that go together.
    let stop = mallet(p, "Stops", 0.0003, &[(0.072, 1.0)]);
    let wood = p.add(
        "modal",
        "Wood",
        json!({
            "model": "Bar", "material": "Wood", "strike": 0, "brightness": 0.5,
            "decay": 0.8, "width": 0.3, "detune_semi": -3,
        }),
    );
    p.wire(&stop, &wood, port::IN, By::Add, 1.0);
    stray(p, &luck, &wood, 1.5);
    p.out(&wood, 0.3);
    let drop = p.add(
        "modal",
        "Drop",
        json!({
            "model": "Glass", "strike": 0, "brightness": 0.35, "decay": 0.4, "beat": 4,
            "width": 0.8,
        }),
    );
    p.wire(&stop, &drop, port::IN, By::Add, 1.0);
    let five = p.add(
        "combine",
        "One of five",
        json!({"a_amount": 1.2, "steps": 2, "low": -1, "high": 1}),
    );
    p.connect(
        (&luck, port::OUT2),
        (&five, port::IN),
        By::Add,
        1.0,
        bend::NONE,
    );
    p.wire(&five, &drop, port::DETUNE, By::Add, 10.0);
    softer(p, &drop, port::M4, -0.3);
    p.out(&drop, 0.2);
    // What flies off the tip.
    let sparks = p.add(
        "particles",
        "Sparks",
        json!({
            "mode": "Burst", "density": 130, "cluster": 0.45, "pitch": 3000, "spread": 1.7,
            "ring": 11, "tone": 0.5, "glide": -0.25, "range": 0.75, "delay": 0.07,
            "time": 0.4, "width": 1, "gain": 0.45,
        }),
    );
    p.turn(0, &sparks, port::M1, By::Add, 0.14);
    p.turn(0, &sparks, port::GAIN, By::Add, 0.12);
    p.turn(1, &sparks, port::M4, By::Add, 0.5);
    p.turn(1, &sparks, port::M3, By::Add, 0.2);
    p.turn(1, &drop, port::GAIN, By::Add, 0.4);
    p.set(&drop, json!({"gain": 0.3}));
    p.start(0, 0.4);
    p.start(1, 0.5);
    p.out(&sparks, 0.8);
    let space = json!({"style": "Room", "decay": 0.5, "high_cut": 8000, "mix": 0.12});
    p.add("space", "", space);
}
